//! Reading a spec out of the documents: the Understand step's pointer from a System to a section.
//! Docs are the source of truth, so what's checked is whether a pointer still lands, whether that
//! section still says what was reviewed, and what authority the document claims for itself. It
//! says nothing about whether code conforms: that takes an assessment.

use std::path::Path;

/// One heading of a Markdown file.
struct Heading {
    depth: usize,
    anchor: String,
    /// Explicit anchors on it (`{#x}`, or an `<a id="x">` line just above).
    explicit: Vec<String>,
    /// Byte offset of its line.
    at: usize,
}

/// The heading's anchor as renderers derive it: lower-cased, punctuation dropped, spaces to `-`.
fn slug(title: &str) -> String {
    let title = title.split(" {#").next().unwrap_or(title);
    title
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// The headings of `text`, ignoring heading-like lines in fenced code. A repeated heading gets
/// `-1`, `-2`, as renderers number them.
fn headings(text: &str) -> Vec<Heading> {
    let mut out: Vec<Heading> = Vec::new();
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    let mut fence: Option<&str> = None;
    let mut pending: Vec<String> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim_end();
        let trimmed = t.trim_start();
        let marker = ["```", "~~~"].into_iter().find(|f| trimmed.starts_with(f));
        match (fence, marker) {
            (Some(f), Some(m)) if f == m => fence = None,
            (None, Some(m)) => fence = Some(m),
            _ => {}
        }
        if fence.is_none() && marker.is_none() {
            let depth = t.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&depth) && t[depth..].starts_with(' ') {
                let title = &t[depth + 1..];
                let base = slug(title);
                let n = seen.entry(base.clone()).or_default();
                let anchor = if *n == 0 {
                    base.clone()
                } else {
                    format!("{base}-{n}")
                };
                *n += 1;
                let mut explicit = std::mem::take(&mut pending);
                if let Some(id) = title
                    .rsplit_once("{#")
                    .and_then(|(_, r)| r.strip_suffix('}'))
                {
                    explicit.push(id.to_owned());
                }
                out.push(Heading {
                    depth,
                    anchor,
                    explicit,
                    at,
                });
            } else if let Some(id) = trimmed
                .strip_prefix("<a id=\"")
                .and_then(|r| r.split('"').next())
            {
                pending.push(id.to_owned());
            }
        }
        at += line.len();
    }
    out
}

/// The section `anchor` names in `text`: from its heading to the next heading of equal or lesser
/// depth (a lesser one ends an enclosing section too). `Err(n)`: `n` headings match (0: gone).
pub fn section<'a>(text: &'a str, anchor: &str) -> Result<&'a str, usize> {
    let hs = headings(text);
    let matches: Vec<usize> = hs
        .iter()
        .enumerate()
        .filter(|(_, h)| h.anchor == anchor || h.explicit.iter().any(|e| e == anchor))
        .map(|(i, _)| i)
        .collect();
    let [i] = matches.as_slice() else {
        return Err(matches.len());
    };
    let h = &hs[*i];
    let end = hs[i + 1..]
        .iter()
        .find(|n| n.depth <= h.depth)
        .map_or(text.len(), |n| n.at);
    Ok(&text[h.at..end])
}

/// Where a document stands relative to what was reviewed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Freshness {
    /// Nobody has recorded reviewing it yet.
    Unreviewed,
    Unchanged,
    Changed,
    Missing(String),
    Ambiguous(usize),
}

impl Freshness {
    pub fn name(&self) -> &'static str {
        match self {
            Freshness::Unreviewed => "unreviewed",
            Freshness::Unchanged => "unchanged",
            Freshness::Changed => "changed",
            Freshness::Missing(_) => "missing",
            Freshness::Ambiguous(_) => "ambiguous",
        }
    }
}

/// The digest of the section `doc` (`path#anchor`, or a whole file) names, read from `file`, and
/// how that compares with `reviewed`. `None` when it can't be read as a section.
pub fn assess(file: &Path, doc: &str, reviewed: Option<&str>) -> (Freshness, Option<String>) {
    let Ok(text) = std::fs::read_to_string(file) else {
        return (Freshness::Missing("the file is gone".into()), None);
    };
    let body = match doc.split_once('#') {
        Some((_, anchor)) => match section(&text, anchor) {
            Ok(s) => s,
            Err(0) => return (Freshness::Missing(format!("no section `{anchor}`")), None),
            Err(n) => return (Freshness::Ambiguous(n), None),
        },
        None => text.as_str(),
    };
    let digest = pw_store::influence::digest(body.as_bytes());
    let f = match reviewed {
        None => Freshness::Unreviewed,
        Some(r) if r == digest => Freshness::Unchanged,
        Some(_) => Freshness::Changed,
    };
    (f, Some(digest))
}

/// The authority a document claims, from where it lives and its own status line, so it can't drift
/// from what the document says. `None` when it doesn't say.
pub fn authority(doc: &str, text: &str) -> Option<&'static str> {
    let path = doc.split('#').next().unwrap_or(doc);
    let path = path.split_once(':').map_or(path, |(_, p)| p);
    let status = text
        .lines()
        .take(12)
        .find(|l| l.to_lowercase().contains("status"))
        .map(str::to_lowercase);
    let proposed = status.as_deref().is_some_and(|s| s.contains("proposed"));
    if path.contains("docs/contracts/") {
        Some("accepted-contract")
    } else if path.contains("docs/decisions/") {
        Some(if proposed {
            "proposed-design"
        } else {
            "accepted-adr"
        })
    } else if path.contains("docs/design/") {
        Some(if proposed {
            "proposed-design"
        } else {
            "accepted-design"
        })
    } else if path.contains("docs/references/") {
        Some("research")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "# Title\n\nintro\n\n## One\n\nbody one\n\n### Sub\n\nsub body\n\n## Two\n\n```md\n## Not a heading\n```\n\ntwo\n\n## Two\n\nsecond two\n\n# Next\n\nend\n";

    #[test]
    fn a_section_ends_at_the_next_heading_of_equal_or_lesser_depth() {
        let one = section(DOC, "one").unwrap();
        assert!(one.contains("sub body"), "it holds its subsections");
        assert!(!one.contains("## Two"));
        let sub = section(DOC, "sub").unwrap();
        assert!(
            sub.contains("sub body") && !sub.contains("## Two"),
            "a lesser heading ends it"
        );
        // A section at the end of its parent stops at the parent's next sibling.
        let last = section(DOC, "two-1").unwrap();
        assert!(last.contains("second two") && !last.contains("# Next"));
    }

    #[test]
    fn fences_hide_headings_and_duplicates_are_numbered() {
        assert!(section(DOC, "not-a-heading").is_err());
        assert!(
            section(DOC, "two").unwrap().contains("Not a heading"),
            "fenced text is body"
        );
        assert!(section(DOC, "two-1").unwrap().contains("second two"));
        assert_eq!(section(DOC, "gone"), Err(0));
    }

    #[test]
    fn explicit_anchors_survive_a_renamed_heading() {
        let text = "<a id=\"stable\"></a>\n## A title\n\nbody\n\n## Other {#mine}\n\nmore\n";
        assert!(section(text, "stable").unwrap().contains("body"));
        assert!(section(text, "mine").unwrap().contains("more"));
        assert!(section(text, "a-title").is_ok());
    }

    #[test]
    fn authority_comes_from_the_document() {
        assert_eq!(
            authority("docs/contracts/cli.md", ""),
            Some("accepted-contract")
        );
        assert_eq!(
            authority(
                "patchwork:docs/decisions/0022-x.md#a",
                "- **Status:** accepted"
            ),
            Some("accepted-adr")
        );
        assert_eq!(
            authority("docs/decisions/0023-x.md", "- **Status:** proposed"),
            Some("proposed-design")
        );
        assert_eq!(authority("docs/references/x.md", ""), Some("research"));
        assert_eq!(authority("README.md", ""), None);
    }
}

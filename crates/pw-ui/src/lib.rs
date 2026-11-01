//! PatchWork panels as HTML fragments generated in Rust (ADR 0004).
//!
//! The desktop shell's TypeScript/JS layer only swaps these fragments into elements by id and
//! forwards clicks: any element with `data-cmd="<command>"` and `data-args='<json>'` invokes
//! that Tauri command, which returns a [`Patch`]. Everything here is pure and unit-tested.
//!
//! Layout and behaviour follow Nif Kit's Block Tree workspace (`docs/contracts/ui-workspace.md`).

use std::collections::BTreeMap;

pub mod activity;
pub mod code_nav;
pub mod details;
pub mod editor;
pub mod explorer;
pub mod files;
pub mod icons;
pub mod isolation;
pub mod panels;
pub mod runs;
pub mod tree;

/// Element id → replacement inner HTML.
pub type Patch = BTreeMap<&'static str, String>;

/// Escape text for HTML element content and double-quoted attributes.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// `data-cmd="…" data-args="…"` attributes for a clickable element.
pub fn cmd(name: &str, args: serde_json::Value) -> String {
    format!(
        r#"data-cmd="{}" data-args="{}""#,
        esc(name),
        esc(&args.to_string())
    )
}

/// The block's display name: `name`, else its id.
/// Nif Kit's global activity line (`activityIndicator.ts`): a sweeping bar on the header's
/// bottom edge while any work is active, and a polite status naming the work for assistive
/// technology. Empty when nothing is active. Presentation only.
pub fn activity_line(labels: &[&str]) -> String {
    if labels.is_empty() {
        return String::new();
    }
    let mut seen: Vec<&str> = Vec::new();
    for l in labels {
        if !seen.contains(l) {
            seen.push(l);
        }
    }
    format!(
        r#"<div class="activity" title="{0}"><div class="activity-bar" aria-hidden="true"><span class="activity-fill"></span></div><span class="activity-status" role="status" aria-live="polite">{0}</span></div>"#,
        esc(&seen.join(", "))
    )
}

#[cfg(test)]
mod activity_tests {
    #[test]
    fn the_activity_line_names_distinct_work_and_is_empty_when_idle() {
        assert_eq!(super::activity_line(&[]), "");
        let html = super::activity_line(&["Loading", "Loading", "Running <x>"]);
        assert!(html.contains(r#"role="status""#) && html.contains("Loading, Running &lt;x&gt;"));
        assert!(super::activity_wheel(true).contains("activity-wheel-large"));
    }
}

/// A row's hover action that blocks one direction or function for isolated testing (Nif Kit's
/// hover trash-can actions): the `ban` icon, hidden until its row is hovered; while `blocked`
/// it stays visible in red and unblocks. `key` is the isolation policy key.
pub fn block_toggle(key: &str, blocked: bool, what: &str) -> String {
    format!(
        r#"<button class="row-action{}" title="{} {}" aria-label="{} {}" {}>{}</button>"#,
        if blocked { " on" } else { "" },
        if blocked { "Unblock" } else { "Block" },
        esc(what),
        if blocked { "Unblock" } else { "Block" },
        esc(what),
        cmd(
            "iso_policy",
            serde_json::json!({ "stitch": key, "policy": if blocked { "pass" } else { "block" } })
        ),
        icons::icon(icons::Icon::Isolate, 14)
    )
}

/// Nif Kit's spinning activity wheel, matching the line; decorative, so label its owner.
pub fn activity_wheel(large: bool) -> String {
    format!(
        r#"<span class="activity-wheel activity-wheel-{}" aria-hidden="true"></span>"#,
        if large { "large" } else { "small" }
    )
}

pub fn label(block: &pw_core::acf::Block) -> &str {
    block.name.as_deref().unwrap_or(&block.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_covers_markup_and_quotes() {
        assert_eq!(
            esc(r#"<a href="x">'&'</a>"#),
            "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;"
        );
    }

    #[test]
    fn command_attributes_are_escaped_json() {
        let a = cmd("select_block", serde_json::json!({ "id": "a\"b" }));
        assert_eq!(
            a,
            r#"data-cmd="select_block" data-args="{&quot;id&quot;:&quot;a\&quot;b&quot;}""#
        );
    }
}

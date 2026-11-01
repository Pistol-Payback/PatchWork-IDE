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

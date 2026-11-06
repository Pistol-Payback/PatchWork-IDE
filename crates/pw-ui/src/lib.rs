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
pub mod console;
pub mod details;
pub mod editor;
pub mod explorer;
pub mod files;
pub mod icons;
pub mod isolation;
pub mod panels;
pub mod runs;
pub mod scripts;
pub mod settings;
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
/// A chip: how it reads comes from its style, its colour from what it stands for. A chip with a
/// `filter` is a button that filters by it; `active` when that filter is on.
pub fn chip(c: &pw_render::panel::Chip, active: bool) -> String {
    use pw_render::panel::ChipStyle;
    let style = match c.style {
        ChipStyle::Label => "label",
        ChipStyle::Role => "role",
        ChipStyle::Class => "class",
        ChipStyle::State => "state",
        ChipStyle::Warn => "warn",
    };
    // Only a colour reaches the style attribute.
    let color = c
        .color
        .as_deref()
        .filter(|h| h.len() == 7 && h.starts_with('#'))
        .filter(|h| h[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|h| format!(r#" style="--chip:{h}""#))
        .unwrap_or_default();
    let count = c
        .count
        .map(|n| format!(r#"<span class="chip-n">{n}</span>"#))
        .unwrap_or_default();
    let on = if active { " active" } else { "" };
    let (hint, text) = (esc(&c.hint), esc(&c.text));
    match &c.filter {
        Some(id) => format!(
            r#"<button class="chip {style}{on}"{color} title="{hint}" {}>{text}{count}</button>"#,
            cmd("tag_filter", serde_json::json!({ "id": id }))
        ),
        None => format!(r#"<span class="chip {style}"{color} title="{hint}">{text}{count}</span>"#),
    }
}

/// Chips in a row.
pub fn chips(list: &[pw_render::panel::Chip], active: Option<&str>) -> String {
    list.iter()
        .map(|c| chip(c, c.filter.is_some() && c.filter.as_deref() == active))
        .collect()
}

/// A count to see without opening something.
pub fn count_pill(n: usize, hint: &str) -> String {
    if n == 0 {
        return String::new();
    }
    format!(
        r#"<span class="count-pill" title="{}">{n}</span>"#,
        esc(hint)
    )
}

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
    fn context_menus_list_items_with_icons_separators_and_danger() {
        use super::{context_menu, icons::Icon, MenuItem};
        assert_eq!(context_menu("Actions", &[]), "");
        let html = context_menu(
            "Actions",
            &[
                MenuItem::new("Go to <Endpoint>", Icon::Link, r#"data-cmd="x""#.into()),
                MenuItem::separator(),
                MenuItem::new("Block", Icon::Isolate, String::new()).danger(),
            ],
        );
        assert!(html.contains(r#"role="menu""#) && html.contains("Go to &lt;Endpoint&gt;"));
        assert!(html.contains(r#"class="menu-sep""#) && html.contains(r#"menu-item danger""#));
        assert!(html.contains(r#"data-cmd="x""#));
    }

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

/// One entry of a context menu (Nif Kit `ContextMenuItem`): a label, an icon, and what it runs
/// — a `data-cmd` attribute string (see [`cmd`]), or `data-copy="…"` to copy text. An empty
/// label is a separator.
#[derive(Debug, Clone, Default)]
pub struct MenuItem {
    pub label: String,
    pub icon: Option<icons::Icon>,
    pub action: String,
    /// Destructive or blocking: drawn in the red token (Nif Kit's danger icon).
    pub danger: bool,
}

impl MenuItem {
    pub fn new(label: impl Into<String>, icon: icons::Icon, action: String) -> MenuItem {
        MenuItem {
            label: label.into(),
            icon: Some(icon),
            action,
            danger: false,
        }
    }

    pub fn danger(mut self) -> MenuItem {
        self.danger = true;
        self
    }

    pub fn separator() -> MenuItem {
        MenuItem::default()
    }
}

/// A context menu (Nif Kit `contextMenu.ts`): a `role="menu"` list of items, each an icon and
/// a label. The page shows it at the pointer and closes it on a choice, Escape, a click
/// elsewhere, scrolling or blur; Rust decides what is in it. Empty when there is nothing to
/// offer.
pub fn context_menu(label: &str, items: &[MenuItem]) -> String {
    let body: String = items
        .iter()
        .map(|i| {
            if i.label.is_empty() {
                return r#"<div class="menu-sep" role="separator"></div>"#.to_owned();
            }
            format!(
                r#"<button class="menu-item{}" role="menuitem" tabindex="-1" {}><span class="menu-icon" aria-hidden="true">{}</span><span class="menu-label">{}</span></button>"#,
                if i.danger { " danger" } else { "" },
                i.action,
                i.icon.map(|ic| icons::icon(ic, 16)).unwrap_or_default(),
                esc(&i.label)
            )
        })
        .collect();
    if body.is_empty() {
        return String::new();
    }
    format!(
        r#"<div class="context-menu" role="menu" aria-label="{}">{body}</div>"#,
        esc(label)
    )
}

/// A `data-menu` attribute: right-click opens the context menu of `target`
/// (`Session::context_menu`).
pub fn menu_attr(target: serde_json::Value) -> String {
    format!(r#"data-menu="{}""#, esc(&target.to_string()))
}

/// Right-click on anything that stands for block `id`: its one menu, whichever panel lists it.
pub fn block_menu(id: &str) -> String {
    menu_attr(serde_json::json!({ "block": id }))
}

/// Right-click on anything that stands for the file at `path`: its one menu, whichever panel
/// lists it.
pub fn file_menu(path: &std::path::Path) -> String {
    menu_attr(serde_json::json!({ "file": path }))
}

/// A control that stands for block `id`: a click selects it, a right-click opens its menu.
pub fn block_link(id: &str) -> String {
    format!(
        "{} {}",
        cmd("select_block", serde_json::json!({ "id": id })),
        block_menu(id)
    )
}

/// Nif Kit's spinning activity wheel, matching the line; decorative, so label its owner.
pub fn activity_wheel(large: bool) -> String {
    format!(
        r#"<span class="activity-wheel activity-wheel-{}" aria-hidden="true"></span>"#,
        if large { "large" } else { "small" }
    )
}

pub fn label(block: pw_core::view::BlockRef<'_>) -> &str {
    block.name.unwrap_or(block.id)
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
    fn a_file_carries_one_menu_wherever_it_is_listed() {
        let root = std::path::PathBuf::from("/w");
        let abs = root.join("a.acf");
        let menu = file_menu(&abs);
        let concepts = files::render(
            &[files::FileEntry {
                root,
                rel: "a.acf".into(),
                abs: abs.clone(),
            }],
            false,
            "",
            None,
        );
        let explorer = explorer::render_search(&[(abs.clone(), "a.acf".into())], false, None);
        let render_tab = editor::tabs(Some("a.acf"), Some(&abs), &[], None);
        for html in [concepts, explorer, render_tab] {
            assert!(html.contains(&menu), "{html}");
        }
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

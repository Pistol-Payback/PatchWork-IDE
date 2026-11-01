//! Icons, drawn as Nif Kit draws them (ADR 0002): inline SVG on a 24-unit grid, stroked in
//! `currentColor` with round caps and joins, so they sit exactly centred and take their
//! control's colour. Geometry comes from Nif Kit (`packages/ui/src/sceneSidebar.ts`,
//! `profileIcons.ts`, `notifications.ts`) and Lucide 0.556.0 (ISC licence,
//! `docs/references/lucide-license.txt`) — the set Nif Kit uses. Unicode glyphs are not icons
//! here: fonts draw them at different sizes and off-centre. (Tree chevrons and the unsaved dot
//! stay glyphs, as in Nif Kit.)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Explorer, folders (Nif Kit's Imports rail icon).
    Folder,
    /// ACF files and the render window (Lucide `waypoints`).
    Graph,
    /// Block types (Lucide `boxes`).
    Blocks,
    /// Render profiles (Lucide `layers`).
    Layers,
    /// Isolation (Lucide `ban`).
    Isolate,
    /// Runs and sessions (Lucide `play`).
    Play,
    /// Rescan (Nif Kit's refresh, Lucide `refresh-cw`).
    Refresh,
    /// New Window (Lucide `app-window`).
    NewWindow,
    /// Problems and warnings (Nif Kit's warning, Lucide `triangle-alert`).
    Warning,
    /// Errors (Lucide `circle-x`).
    Error,
    /// Information (Lucide `info`).
    Info,
    /// Fit view (Lucide `maximize`).
    Fit,
    /// Back to the previous place (Lucide `arrow-left`).
    Back,
    /// A link to another block (Lucide `arrow-right-left`).
    Link,
    /// Into an island: entry points (Lucide `arrow-right-to-line`).
    Inbound,
    /// Out of an island: dependencies, externals (Lucide `arrow-left-to-line`).
    Outbound,
    /// A call to a Stitch's function (Nif Kit's `arrow-right`).
    Call,
    /// Source code: open a definition (Lucide `code`).
    Code,
    /// Copy to the clipboard (Lucide `copy`).
    Copy,
    /// Show what a node contains in its place (Lucide `unfold-vertical`).
    Explode,
    /// Fold it back (Lucide `fold-vertical`).
    Collapse,
}

fn paths(i: Icon) -> &'static str {
    match i {
        Icon::Folder => r#"<path d="M3 6h7l2 3h9v11H3Z"/>"#,
        Icon::Graph => {
            r#"<circle cx="12" cy="4.5" r="2.5"/><path d="m10.2 6.3-3.9 3.9"/><circle cx="4.5" cy="12" r="2.5"/><path d="M7 12h10"/><circle cx="19.5" cy="12" r="2.5"/><path d="m13.8 17.7 3.9-3.9"/><circle cx="12" cy="19.5" r="2.5"/>"#
        }
        Icon::Blocks => {
            r#"<path d="M2.97 12.92A2 2 0 0 0 2 14.63v3.24a2 2 0 0 0 .97 1.71l3 1.8a2 2 0 0 0 2.06 0L12 19v-5.5l-5-3-4.03 2.42Z"/><path d="m7 16.5-4.74-2.85"/><path d="m7 16.5 5-3"/><path d="M7 16.5v5.17"/><path d="M12 13.5V19l3.97 2.38a2 2 0 0 0 2.06 0l3-1.8a2 2 0 0 0 .97-1.71v-3.24a2 2 0 0 0-.97-1.71L17 10.5l-5 3Z"/><path d="m17 16.5-5-3"/><path d="m17 16.5 4.74-2.85"/><path d="M17 16.5v5.17"/><path d="M7.97 4.42A2 2 0 0 0 7 6.13v4.37l5 3 5-3V6.13a2 2 0 0 0-.97-1.71l-3-1.8a2 2 0 0 0-2.06 0l-3 1.8Z"/><path d="M12 8 7.26 5.15"/><path d="m12 8 4.74-2.85"/><path d="M12 13.5V8"/>"#
        }
        Icon::Layers => {
            r#"<path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z"/><path d="M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12"/><path d="M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17"/>"#
        }
        Icon::Isolate => r#"<path d="M4.929 4.929 19.07 19.071"/><circle cx="12" cy="12" r="10"/>"#,
        Icon::Play => {
            r#"<path d="M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z"/>"#
        }
        Icon::Refresh => {
            r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
        }
        Icon::NewWindow => {
            r#"<rect x="2" y="4" width="20" height="16" rx="2"/><path d="M10 4v4"/><path d="M2 8h20"/><path d="M6 4v4"/>"#
        }
        Icon::Warning => {
            r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
        }
        Icon::Error => {
            r#"<circle cx="12" cy="12" r="10"/><path d="m15 9-6 6"/><path d="m9 9 6 6"/>"#
        }
        Icon::Info => {
            r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#
        }
        Icon::Fit => {
            r#"<path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/>"#
        }
        Icon::Back => r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#,
        Icon::Link => {
            r#"<path d="m16 3 4 4-4 4"/><path d="M20 7H4"/><path d="m8 21-4-4 4-4"/><path d="M4 17h16"/>"#
        }
        Icon::Inbound => r#"<path d="M17 12H3"/><path d="m11 18 6-6-6-6"/><path d="M21 5v14"/>"#,
        Icon::Outbound => r#"<path d="M3 19V5"/><path d="m13 6-6 6 6 6"/><path d="M7 12h14"/>"#,
        Icon::Call => r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#,
        Icon::Code => r#"<path d="m16 18 6-6-6-6"/><path d="m8 6-6 6 6 6"/>"#,
        Icon::Copy => {
            r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
        }
        Icon::Explode => {
            r#"<path d="M12 22v-6"/><path d="M12 8V2"/><path d="M4 12H2"/><path d="M10 12H8"/><path d="M16 12h-2"/><path d="M22 12h-2"/><path d="m15 19-3 3-3-3"/><path d="m15 5-3-3-3 3"/>"#
        }
        Icon::Collapse => {
            r#"<path d="M12 22v-6"/><path d="M12 8V2"/><path d="M4 12H2"/><path d="M10 12H8"/><path d="M16 12h-2"/><path d="M22 12h-2"/><path d="m15 19-3-3-3 3"/><path d="m15 5-3 3-3-3"/>"#
        }
    }
}

/// An icon `size` px square: rail and toolbar icons at 18 px and up use Nif Kit's 1.5 stroke,
/// smaller inline icons its 2 stroke.
pub fn icon(i: Icon, size: u32) -> String {
    let stroke = if size >= 18 { "1.5" } else { "2" };
    format!(
        r#"<svg class="ic" viewBox="0 0 24 24" width="{size}" height="{size}" fill="none" stroke="currentColor" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">{}</svg>"#,
        paths(i)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_stroked_svg_on_a_24_grid() {
        for i in [
            Icon::Folder,
            Icon::Graph,
            Icon::Blocks,
            Icon::Layers,
            Icon::Isolate,
            Icon::Play,
            Icon::Refresh,
            Icon::NewWindow,
            Icon::Warning,
            Icon::Error,
            Icon::Info,
            Icon::Fit,
            Icon::Back,
            Icon::Link,
            Icon::Inbound,
            Icon::Outbound,
            Icon::Call,
            Icon::Code,
            Icon::Copy,
            Icon::Explode,
            Icon::Collapse,
        ] {
            let s = icon(i, 20);
            assert!(s.starts_with("<svg") && s.ends_with("</svg>"));
            assert!(s.contains(r#"viewBox="0 0 24 24""#) && s.contains(r#"stroke="currentColor""#));
            assert!(s.contains(r#"fill="none""#));
        }
        assert!(icon(Icon::Warning, 14).contains(r#"stroke-width="2""#));
    }
}

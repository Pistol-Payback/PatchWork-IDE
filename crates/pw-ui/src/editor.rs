//! Code tabs (Nif Kit's shared text editor in the center lane): the document tab strip shared
//! with the render window, and the editor bar. The editor itself is a DOM-only CodeMirror
//! component (`apps/desktop/editor`); everything around it is generated here.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::{cmd, esc};

/// Highlighting the shared editor offers (`html`, `nks`, `json`, `plain`). Presentation only;
/// never a validator.
pub fn language(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "json" => "json",
        "html" | "htm" => "html",
        "nks" | "pws" => "nks",
        _ => "plain",
    }
}

/// One open code tab, as the strip shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabView {
    pub path: PathBuf,
    pub name: String,
    /// Shown in the tooltip: root id and root-relative path.
    pub title: String,
    pub dirty: bool,
    pub read_only: bool,
}

/// The center lane's tab strip: the render window (labelled with the open ACF, if any) then
/// one tab per open file. `active`: the active code tab, `None` = the render window.
/// `render_file`: the file the render window shows.
pub fn tabs(
    render_label: Option<&str>,
    render_file: Option<&Path>,
    tabs: &[TabView],
    active: Option<&Path>,
) -> String {
    let mut html = format!(
        r#"<button class="doc-tab render{}" title="Render window — drag out for its own window" data-tab-path="" {} {}><span class="doc-ic">{}</span><span class="doc-name">{}</span></button>"#,
        if active.is_none() { " active" } else { "" },
        cmd("activate_tab", json!({ "path": null })),
        render_file.map(crate::file_menu).unwrap_or_default(),
        crate::icons::icon(crate::icons::Icon::Graph, 14),
        esc(render_label.unwrap_or("Render")),
    );
    for t in tabs {
        let on = active == Some(t.path.as_path());
        html.push_str(&format!(
            r#"<div class="doc-tab{}{}" title="{}" data-tab-path="{}" {}><button class="doc-open" {}><span class="doc-name">{}</span>{}{}</button><button class="doc-close" title="Close" {}>×</button></div>"#,
            if on { " active" } else { "" },
            if t.dirty { " dirty" } else { "" },
            esc(&t.title),
            esc(&t.path.to_string_lossy()),
            crate::file_menu(&t.path),
            cmd("activate_tab", json!({ "path": t.path })),
            esc(&t.name),
            if t.read_only { r#"<span class="ex-ro" title="Read-only reference">REF</span>"# } else { "" },
            if t.dirty { r#"<span class="doc-dirty" title="Unsaved changes">●</span>"# } else { "" },
            cmd("close_tab", json!({ "path": t.path })),
        ));
    }
    html
}

/// The bar above the active editor: its path, and Find / Undo / Redo / Save. Find, Undo and
/// Redo are the shared editor's toolbar commands; Save goes through Rust (`save_file`).
pub fn bar(t: &TabView) -> String {
    let save = if t.read_only {
        r#"<span class="dim">Read-only reference</span>"#.to_owned()
    } else {
        format!(
            r#"<button class="btn{}" data-editor-save title="Save (Ctrl+S)">Save</button>"#,
            if t.dirty { " primary" } else { "" }
        )
    };
    format!(
        r#"<span class="editor-path" title="{}">{}</span><span class="editor-actions"><button class="btn" data-text-editor-command="find" title="Find (Ctrl+F)">Find</button><button class="btn" data-text-editor-command="undo" title="Undo (Ctrl+Z)">Undo</button><button class="btn" data-text-editor-command="redo" title="Redo (Ctrl+Y)">Redo</button>{save}</span><span class="editor-pos" id="editor-pos"></span>"#,
        esc(&t.path.to_string_lossy()),
        esc(&t.title),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(dirty: bool, read_only: bool) -> TabView {
        TabView {
            path: PathBuf::from("/w/src/main.rs"),
            name: "main.rs".into(),
            title: "patchwork/src/main.rs".into(),
            dirty,
            read_only,
        }
    }

    #[test]
    fn languages_follow_extensions_and_default_to_plain() {
        assert_eq!(language(Path::new("a/b.json")), "json");
        assert_eq!(language(Path::new("x.ACF")), "plain");
        assert_eq!(language(Path::new("index.html")), "html");
        assert_eq!(language(Path::new("s.pws")), "nks");
        assert_eq!(language(Path::new("main.rs")), "plain");
        assert_eq!(language(Path::new("Makefile")), "plain");
    }

    #[test]
    fn strip_marks_the_active_tab_dirty_files_and_references() {
        let html = tabs(Some("patchwork.acf"), None, &[tab(true, false)], None);
        assert!(html.contains(r#"doc-tab render active"#) && html.contains("patchwork.acf"));
        assert!(html.contains("doc-tab dirty") && html.contains("doc-dirty"));
        let html = tabs(
            None,
            None,
            &[tab(false, true)],
            Some(Path::new("/w/src/main.rs")),
        );
        assert!(html.contains(r#"doc-tab render""#) && html.contains("doc-tab active"));
        assert!(html.contains(r#"class="ex-ro""#) && html.contains(">Render<"));
        assert!(bar(&tab(false, true)).contains("Read-only reference"));
        assert!(bar(&tab(true, false)).contains(r#"btn primary" data-editor-save"#));
    }
}

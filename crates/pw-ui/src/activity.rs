//! Live activity in Block Details (docs/design/live-activity.md): the code changes seen this
//! session under the selected block, newest first, each opening its code.

use std::path::Path;

use pw_core::acf::ConceptFile;
use pw_isolate::code::Touch;

use crate::{esc, label};

fn ago(seconds: f32) -> String {
    match seconds as u64 {
        0..=59 => format!("{}s ago", seconds as u64),
        s @ 60..=3599 => format!("{}m ago", s / 60),
        s => format!("{}h ago", s / 3600),
    }
}

/// `events`: (age in seconds, touch), newest first. Empty when there is nothing to show.
pub fn changes(acf: &ConceptFile, events: &[(f32, &Touch)], root: &Path, max: usize) -> String {
    if events.is_empty() {
        return String::new();
    }
    let name = |id: &str| {
        acf.blocks
            .iter()
            .find(|b| b.id == id)
            .map_or(id.to_owned(), |b| label(b).to_owned())
    };
    let rows: String = events
        .iter()
        .take(max)
        .map(|(age, t)| {
            let at = if t.line > 0 {
                format!("{}:{}", t.file, t.line)
            } else {
                t.file.clone()
            };
            format!(
                r#"<div class="rel-row act-{}"><span class="end"><b>{}</b> {} · {}</span><div class="rel-ends"><span class="dim">{} · {}</span> {}</div></div>"#,
                esc(&t.kind),
                esc(&t.change),
                esc(&t.what),
                if t.block.is_empty() {
                    "<b class=\"iso-warn\">no System owns it</b>".to_owned()
                } else {
                    esc(&name(&t.block))
                },
                esc(&t.kind),
                ago(*age),
                crate::code_nav::location(root, &t.file, (t.line > 0).then_some(t.line), &at),
            )
        })
        .collect();
    format!(
        r#"<div class="sec act-changes"><div class="sec-h">Changes<span class="sec-n">{}</span></div>{rows}</div>"#,
        events.len()
    )
}

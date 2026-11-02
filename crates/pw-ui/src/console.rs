//! The console under the render window (Nif Kit's Program console): build and command output,
//! notices and errors, newest last. Rust owns the rows; the page only appends what is new and
//! drops what fell off the front (`@console` patches), so a long build costs one row per line.
//! Bounded like Nif Kit's: at most `MAX_ROWS` rows and `MAX_CHARS` characters, each row at most
//! `MAX_ROW_CHARS`; what is discarded is counted and shown.

use std::collections::VecDeque;

use serde_json::json;

use crate::esc;

pub const MAX_ROWS: usize = 5000;
pub const MAX_CHARS: usize = 2 * 1024 * 1024;
pub const MAX_ROW_CHARS: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// A command the console ran, as typed (`$ patchwork …`).
    Command,
    Info,
    Output,
    Warning,
    Error,
    /// A job that finished well.
    Success,
}

impl Level {
    /// Its name: the page's class and the console record's `level`.
    pub fn name(self) -> &'static str {
        self.class()
    }

    fn class(self) -> &'static str {
        match self {
            Level::Command => "command",
            Level::Info => "info",
            Level::Output => "output",
            Level::Warning => "warning",
            Level::Error => "error",
            Level::Success => "success",
        }
    }

    /// The level of a line of tool output: compiler and test diagnostics stand out.
    pub fn of_output(line: &str) -> Level {
        let t = line.trim_start();
        // `[repo] error[E0063]: …` from a build streams with its repository first.
        let t = match t.strip_prefix('[').and_then(|r| r.split_once("] ")) {
            Some((_, rest)) => rest.trim_start(),
            None => t,
        };
        if t.starts_with("error") || t.starts_with("FAILED") || t.contains("panicked at") {
            Level::Error
        } else if t.starts_with("warning") {
            Level::Warning
        } else {
            Level::Output
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    seq: u64,
    level: Level,
    /// Where it came from: a job (`patchwork:rebuild`), `console`, `notice`.
    context: String,
    text: String,
}

#[derive(Debug, Default)]
pub struct Console {
    rows: VecDeque<Row>,
    chars: usize,
    discarded: u64,
    next: u64,
    /// The page's rows: the first one's seq and one past the last (`None`: the page must be
    /// redrawn whole).
    page: Option<(u64, u64)>,
}

impl Console {
    pub fn push(&mut self, level: Level, context: &str, text: &str) {
        let text = if text.chars().count() > MAX_ROW_CHARS {
            let cut: String = text.chars().take(MAX_ROW_CHARS - 14).collect();
            cut + "… [truncated]"
        } else {
            text.to_owned()
        };
        self.chars += text.len();
        self.rows.push_back(Row {
            seq: self.next,
            level,
            context: context.to_owned(),
            text,
        });
        self.next += 1;
        while self.rows.len() > MAX_ROWS || self.chars > MAX_CHARS {
            let Some(old) = self.rows.pop_front() else {
                break;
            };
            self.chars -= old.text.len();
            self.discarded += 1;
        }
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.chars = 0;
        self.discarded = 0;
        self.page = None;
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Errors among the rows (the Console tab's badge).
    pub fn errors(&self) -> usize {
        self.rows.iter().filter(|r| r.level == Level::Error).count()
    }

    /// The whole console from scratch (a page load).
    pub fn redraw(&mut self) {
        self.page = None;
    }

    /// The `@console` patch bringing the page up to date, `None` when it already is: `reset`
    /// (replace every row), `drop` (rows to remove from the front), `append` (new rows' HTML)
    /// and `status`.
    pub fn patch(&mut self) -> Option<String> {
        let first = self.rows.front().map_or(self.next, |r| r.seq);
        let (reset, from, drop) = match self.page {
            Some((pf, pe)) if pe == self.next && pf == first => return None,
            Some((pf, pe)) if pe <= self.next => (false, pe, first.saturating_sub(pf)),
            _ => (true, first, 0),
        };
        let append: String = self
            .rows
            .iter()
            .filter(|r| r.seq >= from)
            .map(row_html)
            .collect();
        self.page = Some((first, self.next));
        Some(
            json!({
                "reset": reset,
                "drop": drop,
                "append": append,
                "status": self.status(),
            })
            .to_string(),
        )
    }

    fn status(&self) -> String {
        let n = self.rows.len();
        let mut s = if n == 0 {
            "No output.".to_owned()
        } else {
            format!("{n} {}", if n == 1 { "line" } else { "lines" })
        };
        let e = self.errors();
        if e > 0 {
            s.push_str(&format!(" · {e} error{}", if e == 1 { "" } else { "s" }));
        }
        if self.discarded > 0 {
            s.push_str(&format!(" · {} older discarded", self.discarded));
        }
        s
    }
}

fn row_html(r: &Row) -> String {
    format!(
        r#"<div class="console-line" data-level="{}"><span class="console-ctx">{}</span>{}</div>"#,
        r.level.class(),
        esc(&r.context),
        esc(&r.text)
    )
}

/// The bottom panel's tab row: Information and Console (with its errors).
pub fn tabs(console_active: bool, errors: usize, running: bool) -> String {
    let tab = |active: bool, key: &str, label: String| {
        format!(
            r#"<button class="bottom-tab{}" role="tab" aria-selected="{active}" {}>{label}</button>"#,
            if active { " active" } else { "" },
            crate::cmd("bottom_tab", json!({ "tab": key }))
        )
    };
    let badge = match (errors, running) {
        (0, true) => r#" <span class="badge">running</span>"#.to_owned(),
        (0, false) => String::new(),
        (e, _) => format!(r#" <span class="badge error">{e}</span>"#),
    };
    format!(
        "{}{}",
        tab(!console_active, "info", "Information".into()),
        tab(console_active, "console", format!("Console{badge}"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(c: &mut Console) -> serde_json::Value {
        serde_json::from_str(&c.patch().expect("a change")).unwrap()
    }

    #[test]
    fn the_page_gets_only_what_is_new_and_what_fell_off() {
        let mut c = Console::default();
        c.push(Level::Command, "console", "$ patchwork check");
        let p = patch(&mut c);
        assert_eq!(p["reset"], true);
        assert!(p["append"].as_str().unwrap().contains("$ patchwork check"));
        assert!(c.patch().is_none(), "nothing new");
        c.push(
            Level::Error,
            "patchwork:rebuild",
            "[plugins] error[E0063]: <missing>",
        );
        let p = patch(&mut c);
        assert_eq!(
            (p["reset"].as_bool(), p["drop"].as_u64()),
            (Some(false), Some(0))
        );
        let html = p["append"].as_str().unwrap();
        assert!(
            html.contains("&lt;missing&gt;") && !html.contains("check"),
            "{html}"
        );
        assert_eq!(p["status"], "2 lines · 1 error");
        // Past the bound the oldest rows go, and the page drops them too.
        for i in 0..MAX_ROWS {
            c.push(Level::Output, "job", &format!("line {i}"));
        }
        let p = patch(&mut c);
        assert_eq!(p["drop"], 2);
        assert_eq!(c.len(), MAX_ROWS);
        assert!(p["status"].as_str().unwrap().contains("2 older discarded"));
        c.redraw();
        assert_eq!(patch(&mut c)["reset"], true);
        c.clear();
        assert_eq!(patch(&mut c)["status"], "No output.");
    }

    #[test]
    fn build_diagnostics_stand_out() {
        assert_eq!(
            Level::of_output("[plugins] error[E0063]: missing"),
            Level::Error
        );
        assert_eq!(Level::of_output("warning: unused"), Level::Warning);
        assert_eq!(
            Level::of_output("[patchwork]    Compiling pw-core"),
            Level::Output
        );
        assert_eq!(
            Level::of_output("thread 'x' panicked at src/a.rs"),
            Level::Error
        );
        let long = "x".repeat(MAX_ROW_CHARS + 10);
        let mut c = Console::default();
        c.push(Level::Output, "job", &long);
        assert!(patch(&mut c)["append"]
            .as_str()
            .unwrap()
            .contains("[truncated]"));
    }
}

//! Console sessions on disk (contract `docs/contracts/console.md`, phase K1): every process
//! PatchWork runs for the user — a console line, a context-menu job — recorded under the Work
//! Space's `.patchwork/console/<id>/` as it runs (`session.json`, output as JSON lines), so the
//! user's window, another window and agents through the CLI read one record, live and after the
//! process ended. Lines are redacted before they are written; logs, sessions and reads are
//! bounded and say what they dropped.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::workspace::Workspace;

/// Most lines one session's log keeps (older ones are dropped, counted).
pub const MAX_LINES: u64 = 200_000;
/// Most bytes one session's log keeps.
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Longest line recorded.
pub const MAX_LINE_CHARS: usize = 16 * 1024;
/// Sessions kept per Work Space (the oldest ended ones go first).
pub const MAX_SESSIONS: usize = 200;
/// Most lines one read returns.
pub const MAX_READ: usize = 5_000;
/// Longest a follow waits for new lines.
pub const MAX_FOLLOW_SECS: u64 = 60;

/// What replaces a secret in a recorded line.
pub const REDACTED: &str = "«redacted»";

/// One process PatchWork started, as recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    /// Where it came from: `console` (a typed line), a function (`patchwork:rebuild`).
    pub context: String,
    /// The line or command it runs.
    pub line: String,
    pub cwd: PathBuf,
    /// The window (process id) that started it.
    pub window: u32,
    pub pid: Option<u32>,
    /// `running`, `exited`, `failed` (it could not start or ended abnormally), `stopped`.
    pub state: String,
    pub exit_code: Option<i32>,
    /// Milliseconds since the Unix epoch.
    pub started_at: u64,
    pub ended_at: Option<u64>,
    /// Lines written, and lines dropped by the log's bounds.
    pub lines: u64,
    pub dropped: u64,
}

/// One recorded line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// Its number in the session (from 1; numbers survive dropping older lines).
    pub n: u64,
    /// Milliseconds since the Unix epoch.
    pub t: u64,
    /// `out` or `err`.
    pub stream: String,
    /// `command`, `output`, `warning`, `error`, `info`, `success`.
    pub level: String,
    pub text: String,
}

/// The console folder of a Work Space: `.patchwork/console` in its folder.
pub fn dir_for(ws: &Workspace) -> Option<PathBuf> {
    let folder = ws
        .file
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| ws.primary().next().map(|r| r.path.clone()))?;
    Some(folder.join(".patchwork").join("console"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A sortable session id: the start time and a counter (`20261102-043512-123-1`).
fn new_id(dir: &Path) -> String {
    let ms = now_ms();
    let (secs, milli) = (ms / 1000, ms % 1000);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let stem = format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}-{milli:03}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    );
    (1..)
        .map(|k| format!("{stem}-{k}"))
        .find(|id| !dir.join(id).exists())
        .unwrap_or(stem)
}

/// Redact secrets from a line: values of credential-shaped assignments (`API_KEY=…`,
/// `"token": "…"`, `password: …`), bearer tokens. Private-key blocks are handled by
/// [`Recorder`] (they span lines).
pub fn redact(line: &str) -> String {
    const WORDS: [&str; 7] = [
        "key",
        "token",
        "secret",
        "password",
        "passwd",
        "pwd",
        "credential",
    ];
    let lower = line.to_lowercase();
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'=' || c == b':' {
            // The name before it (skipping a closing quote and spaces).
            let mut j = i;
            while j > 0 && matches!(bytes[j - 1], b' ' | b'"' | b'\'') {
                j -= 1;
            }
            let mut k = j;
            while k > 0
                && (bytes[k - 1].is_ascii_alphanumeric()
                    || matches!(bytes[k - 1], b'_' | b'-' | b'.'))
            {
                k -= 1;
            }
            let name = &lower[k..j];
            // `https://` and `C:\` are not assignments.
            let url = line[i..].starts_with("://") || (c == b':' && j - k == 1);
            if !url && !name.is_empty() && WORDS.iter().any(|w| name.contains(w)) {
                out.push(c as char);
                i += 1;
                // Keep spaces and an opening quote, redact the value up to its end.
                while i < bytes.len() && matches!(bytes[i], b' ' | b'"' | b'\'') {
                    out.push(bytes[i] as char);
                    i += 1;
                }
                let start = i;
                while i < bytes.len()
                    && !matches!(bytes[i], b' ' | b'"' | b'\'' | b',' | b';' | b'}' | b'&')
                {
                    i += 1;
                }
                if i > start {
                    out.push_str(REDACTED);
                }
                continue;
            }
        }
        if lower[i..].starts_with("bearer ") && line.is_char_boundary(i) {
            out.push_str(&line[i..i + 7]);
            i += 7;
            let start = i;
            while i < bytes.len() && !matches!(bytes[i], b' ' | b'"' | b'\'') {
                i += 1;
            }
            if i > start {
                out.push_str(REDACTED);
            }
            continue;
        }
        // Copy one whole character.
        let ch = line[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Writes one session's record as its process runs.
pub struct Recorder {
    dir: PathBuf,
    session: Session,
    bytes: u64,
    in_key: bool,
    /// The current output file's line count (the log is two files: `output.0` older, `output.1`
    /// newer; when the newer one holds half the bounds it becomes the older one).
    current_lines: u64,
}

impl Recorder {
    /// Start recording a session in console folder `root`; older ended sessions beyond
    /// [`MAX_SESSIONS`] are removed.
    pub fn start(root: &Path, context: &str, line: &str, cwd: &Path) -> Result<Recorder, String> {
        std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
        prune(root);
        let id = new_id(root);
        let dir = root.join(&id);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let r = Recorder {
            dir,
            session: Session {
                id,
                context: context.to_owned(),
                line: redact(line),
                cwd: cwd.to_path_buf(),
                window: std::process::id(),
                pid: None,
                state: "running".into(),
                exit_code: None,
                started_at: now_ms(),
                ended_at: None,
                lines: 0,
                dropped: 0,
            },
            bytes: 0,
            in_key: false,
            current_lines: 0,
        };
        r.save()?;
        Ok(r)
    }

    pub fn id(&self) -> &str {
        &self.session.id
    }

    pub fn set_pid(&mut self, pid: u32) {
        self.session.pid = Some(pid);
        let _ = self.save();
    }

    /// Record a line (redacted, cut to [`MAX_LINE_CHARS`]). `stderr`: from the error stream.
    pub fn line(&mut self, stderr: bool, level: &str, text: &str) {
        // A private-key block, from its BEGIN line through its END line.
        let begins = text.contains("-----BEGIN") && text.contains("PRIVATE KEY");
        let ends = text.contains("-----END") && text.contains("PRIVATE KEY");
        let text = if self.in_key || begins {
            self.in_key = !ends;
            REDACTED.to_owned()
        } else {
            redact(text)
        };
        let text = if text.chars().count() > MAX_LINE_CHARS {
            let cut: String = text.chars().take(MAX_LINE_CHARS - 14).collect();
            cut + "… [truncated]"
        } else {
            text
        };
        self.session.lines += 1;
        let rec = json!({
            "n": self.session.lines,
            "t": now_ms(),
            "stream": if stderr { "err" } else { "out" },
            "level": level,
            "text": text,
        })
        .to_string();
        // Half the bounds per file: when the newer one is full it becomes the older one.
        if self.current_lines >= MAX_LINES / 2 || self.bytes >= MAX_BYTES / 2 {
            let older = self.dir.join("output.0.jsonl");
            self.session.dropped += count_lines(&older);
            let _ = std::fs::remove_file(&older);
            let _ = std::fs::rename(self.dir.join("output.1.jsonl"), &older);
            self.current_lines = 0;
            self.bytes = 0;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("output.1.jsonl"));
        if let Ok(mut f) = file {
            let _ = writeln!(f, "{rec}");
        }
        self.current_lines += 1;
        self.bytes += rec.len() as u64 + 1;
        // The record's counts stay current for readers (cheaply: every 64 lines).
        if self.session.lines.is_multiple_of(64) {
            let _ = self.save();
        }
    }

    /// The process ended: `state` (`exited`, `failed`, `stopped`) and its exit code.
    pub fn finish(&mut self, state: &str, exit_code: Option<i32>) {
        self.session.state = state.to_owned();
        self.session.exit_code = exit_code;
        self.session.ended_at = Some(now_ms());
        let _ = self.save();
    }

    fn save(&self) -> Result<(), String> {
        let f = self.dir.join("session.json");
        let tmp = self.dir.join("session.json.tmp");
        let text = serde_json::to_string_pretty(&self.session).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &f).map_err(|e| format!("{}: {e}", f.display()))
    }
}

fn count_lines(f: &Path) -> u64 {
    std::fs::read(f).map_or(0, |b| b.iter().filter(|&&c| c == b'\n').count() as u64)
}

/// Remove the oldest ended sessions beyond [`MAX_SESSIONS`] (running ones are kept).
fn prune(root: &Path) {
    let all = list(root);
    let ended: Vec<&Session> = all.iter().filter(|s| s.state != "running").collect();
    let excess = all.len().saturating_sub(MAX_SESSIONS - 1);
    for s in ended.iter().rev().take(excess) {
        let _ = std::fs::remove_dir_all(root.join(&s.id));
    }
}

/// Every session in console folder `root`, newest first.
pub fn list(root: &Path) -> Vec<Session> {
    let mut out: Vec<Session> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .take(MAX_SESSIONS * 4)
        .filter_map(|e| {
            let t = std::fs::read_to_string(e.path().join("session.json")).ok()?;
            serde_json::from_str(&t).ok()
        })
        .collect();
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// One session's record.
pub fn session(root: &Path, id: &str) -> Result<Session, String> {
    if id.is_empty() || id.contains(['/', '\\']) || id.contains("..") {
        return Err(format!("`{id}` is not a console session id"));
    }
    let f = root.join(id).join("session.json");
    let t = std::fs::read_to_string(&f).map_err(|_| format!("no console session `{id}`"))?;
    serde_json::from_str(&t).map_err(|e| format!("{}: {e}", f.display()))
}

/// What a read selects.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Only lines numbered above this (to follow: pass the last read's `next`).
    pub since: Option<u64>,
    /// Only the last `tail` matching lines.
    pub tail: Option<usize>,
    /// `out` or `err`.
    pub stream: Option<String>,
    /// Levels to keep (`error`, `warning`, …).
    pub levels: Vec<String>,
    /// Text the line contains (case-insensitive).
    pub text: Option<String>,
    /// At most this many lines (bounded by [`MAX_READ`]).
    pub max: Option<usize>,
}

/// A read: the session, its matching lines, the number to pass as `since` next time, and
/// whether a bound cut the result.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Read {
    pub session: Session,
    pub lines: Vec<Line>,
    pub next: u64,
    pub truncated: bool,
    /// Lines the log's bounds dropped before any read could see them.
    pub dropped: u64,
}

/// Read session `id`'s output.
pub fn read(root: &Path, id: &str, q: &Query) -> Result<Read, String> {
    let session = session(root, id)?;
    let dir = root.join(id);
    let since = q.since.unwrap_or(0);
    let needle = q.text.as_ref().map(|t| t.to_lowercase());
    let mut lines: Vec<Line> = Vec::new();
    let mut last = since;
    for f in ["output.0.jsonl", "output.1.jsonl"] {
        let Ok(text) = std::fs::read_to_string(dir.join(f)) else {
            continue;
        };
        for l in text.lines() {
            let Ok(line) = serde_json::from_str::<Line>(l) else {
                continue;
            };
            if line.n <= since {
                continue;
            }
            last = last.max(line.n);
            if q.stream.as_ref().is_some_and(|s| *s != line.stream)
                || (!q.levels.is_empty() && !q.levels.contains(&line.level))
                || needle
                    .as_ref()
                    .is_some_and(|n| !line.text.to_lowercase().contains(n))
            {
                continue;
            }
            lines.push(line);
        }
    }
    let max = q.max.unwrap_or(MAX_READ).min(MAX_READ);
    let keep = q.tail.unwrap_or(max).min(max);
    let truncated = lines.len() > keep;
    if truncated {
        if q.tail.is_some() {
            lines.drain(..lines.len() - keep);
        } else {
            // From the start: the next read continues after the last line returned.
            lines.truncate(keep);
            last = lines.last().map_or(since, |l| l.n);
        }
    }
    Ok(Read {
        dropped: session.dropped,
        session,
        lines,
        next: last,
        truncated,
    })
}

/// Read session `id` after `since`, waiting up to `wait_secs` (at most [`MAX_FOLLOW_SECS`]) for
/// new lines or for it to end: an agent follows a dev server without polling tightly.
pub fn follow(root: &Path, id: &str, q: &Query, wait_secs: u64) -> Result<Read, String> {
    let until =
        std::time::Instant::now() + std::time::Duration::from_secs(wait_secs.min(MAX_FOLLOW_SECS));
    loop {
        let r = read(root, id, q)?;
        if !r.lines.is_empty() || r.session.state != "running" || std::time::Instant::now() >= until
        {
            return Ok(r);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_redacted() {
        assert_eq!(redact("API_KEY=abc123 next"), "API_KEY=«redacted» next");
        assert_eq!(
            redact(r#"{"token": "s3cr3t", "user": "x"}"#),
            r#"{"token": "«redacted»", "user": "x"}"#
        );
        assert_eq!(redact("password: hunter2"), "password: «redacted»");
        assert_eq!(
            redact("Authorization: Bearer eyJabc.def"),
            "Authorization: Bearer «redacted»"
        );
        // Not secrets: URLs, drive letters, ordinary assignments.
        assert_eq!(
            redact("see https://example.com/x"),
            "see https://example.com/x"
        );
        assert_eq!(redact(r"C:\Users\x"), r"C:\Users\x");
        assert_eq!(
            redact("VITE v5.0 ready in 300 ms"),
            "VITE v5.0 ready in 300 ms"
        );
        assert_eq!(redact("mode=dev"), "mode=dev");
    }

    #[test]
    fn a_session_is_recorded_read_followed_and_bounded() {
        let root = std::env::temp_dir().join(format!("pw-console-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut r = Recorder::start(&root, "console", "npm run dev", Path::new(".")).unwrap();
        r.set_pid(42);
        r.line(false, "output", "VITE ready");
        r.line(true, "error", "error: boom");
        r.line(false, "output", "SECRET_TOKEN=xyz");
        r.line(false, "output", "-----BEGIN PRIVATE KEY-----");
        r.line(false, "output", "MIIEv");
        r.line(false, "output", "-----END PRIVATE KEY-----");
        r.line(false, "output", "after");
        let id = r.id().to_owned();
        let all = read(&root, &id, &Query::default()).unwrap();
        assert_eq!(all.session.state, "running");
        assert_eq!(all.session.pid, Some(42));
        assert_eq!(all.lines.len(), 7);
        assert_eq!(all.next, 7);
        assert_eq!(all.lines[2].text, "SECRET_TOKEN=«redacted»");
        assert!(
            all.lines[3..6].iter().all(|l| l.text == REDACTED),
            "{:?}",
            all.lines
        );
        assert_eq!(all.lines[6].text, "after");
        let errors = read(
            &root,
            &id,
            &Query {
                levels: vec!["error".into()],
                ..Query::default()
            },
        )
        .unwrap();
        assert_eq!(errors.lines.len(), 1);
        let tail = read(
            &root,
            &id,
            &Query {
                tail: Some(2),
                ..Query::default()
            },
        )
        .unwrap();
        assert!(tail.truncated && tail.lines[1].text == "after");
        // Following from the end waits for a new line, then returns it.
        let q = Query {
            since: Some(7),
            ..Query::default()
        };
        assert!(follow(&root, &id, &q, 0).unwrap().lines.is_empty());
        r.line(false, "output", "hmr update");
        assert_eq!(
            follow(&root, &id, &q, 1).unwrap().lines[0].text,
            "hmr update"
        );
        r.finish("exited", Some(0));
        let listed = list(&root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].state, "exited");
        assert!(session(&root, "../x").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}

//! Structured fuzzing (ADR 0008, `docs/design/verified-optimization.md` §5): inputs are a
//! [`layout`] tree over bytes, so the fuzzer knows which bytes to generate and which to leave
//! alone, keeps derived framing (lengths, counts, checksums) valid, and shrinks a failing input
//! while keeping its structure. Format-agnostic: text protocols, JSON and binary headers are
//! all layouts.
//!
//! Not coverage-guided: inputs are generated and mutated within the layout, panics are caught,
//! hangs are caught by a watchdog, and findings are de-duplicated by location. Each target runs
//! in its own process (`pw-fuzz-targets`), so an abort (e.g. stack overflow) loses only that
//! target, and `inflight` keeps the input that killed it.

pub mod layout;

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use layout::{render, Gen, IntEnc, Node, Val};
use serde::Serialize;

/// A fuzz target: a layout and a function that takes its bytes. It must not panic or hang.
pub struct Target {
    pub name: &'static str,
    /// The System whose code this exercises (findings land there unless the panic location
    /// maps to another System's file).
    pub system: &'static str,
    /// The Stitch it enters through, when it models one.
    pub stitch: Option<&'static str>,
    pub summary: &'static str,
    pub layout: fn() -> Node,
    pub run: fn(&[u8]),
}

#[derive(Debug, Clone)]
pub struct Budget {
    pub seconds: f64,
    pub max_execs: u64,
    /// One execution longer than this is a hang.
    pub hang_ms: u64,
    pub seed: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            seconds: 10.0,
            max_execs: u64::MAX,
            hang_ms: 2000,
            seed: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// `panic` or `hang`.
    pub kind: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The (shrunk) input, hex.
    pub input_hex: String,
    /// The input as text, lossy and clipped, for reading.
    pub input_text: String,
    pub original_len: usize,
    /// A derived field (length, count, checksum) was deliberately wrong in this input.
    pub framing_broken: bool,
    /// How many executions hit this same finding.
    pub hits: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub target: String,
    pub system: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stitch: Option<String>,
    pub seed: u64,
    pub execs: u64,
    pub seconds: f64,
    pub findings: Vec<Finding>,
    /// Always `structured` (layout-driven, no coverage feedback).
    pub engine: &'static str,
}

/// xorshift64*: small, fast, reproducible.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    /// Uniform in `0..n` (`n` > 0).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }
}

/// Values that break parsers: empty, NUL, escapes, separators, huge numbers, bad UTF-8, glob
/// stars, long runs.
fn interesting(rng: &mut Rng) -> Vec<u8> {
    const SMALL: &[&[u8]] = &[
        b"",
        b"\0",
        b"\xff\xff\xff\xff",
        b"%",
        b"%%",
        b"%zz",
        b"%c3",
        b"../../",
        b"\r\n",
        b"\r\n\r\n",
        "\u{e9}".as_bytes(),
        b"\xc0\x80",
        b"\xed\xa0\x80",
        b"99999999999999999999999",
        b"-1",
        b"0",
        b"[",
        b"]",
        b"{",
        b"\"",
        b"\\",
        b"=",
        b"&",
        b"?",
        b":",
        b"/",
        b"\t",
    ];
    match rng.below(SMALL.len() + 3) {
        i if i < SMALL.len() => SMALL[i].to_vec(),
        i if i == SMALL.len() => b"*".repeat(1 + rng.below(40)),
        i if i == SMALL.len() + 1 => b"**/".repeat(1 + rng.below(16)),
        _ => vec![b'A'; 256 << rng.below(5)],
    }
}

fn length(rng: &mut Rng, min: usize, max: usize) -> usize {
    // Mostly short, sometimes anywhere up to max.
    let cap = if rng.chance(90) {
        max.min(min + 16)
    } else {
        max
    };
    min + rng.below(cap.saturating_sub(min) + 1)
}

pub fn gen_bytes(g: &Gen, rng: &mut Rng) -> Vec<u8> {
    match g {
        Gen::Bytes { min, max } => {
            if rng.chance(20) {
                return interesting(rng);
            }
            (0..length(rng, *min, *max))
                .map(|_| rng.next_u64() as u8)
                .collect()
        }
        Gen::Text { alphabet, min, max } => {
            if rng.chance(15) || alphabet.is_empty() {
                return interesting(rng);
            }
            (0..length(rng, *min, *max))
                .map(|_| alphabet[rng.below(alphabet.len())])
                .collect()
        }
        Gen::Int { min, max, enc } => {
            let span = max.saturating_sub(*min);
            let v = match rng.below(6) {
                0 => *min,
                1 => *max,
                2 => min.saturating_add(1).min(*max),
                3 => max.saturating_sub(1).max(*min),
                _ => {
                    min + if span == u64::MAX {
                        rng.next_u64()
                    } else {
                        rng.next_u64() % (span + 1)
                    }
                }
            };
            enc.encode(v)
        }
        Gen::OneOf(options) => {
            if options.is_empty() || rng.chance(10) {
                interesting(rng)
            } else {
                options[rng.below(options.len())].clone()
            }
        }
    }
}

/// A fresh input for the layout.
pub fn generate(n: &Node, rng: &mut Rng) -> Val {
    match n {
        Node::Fixed(_) => Val::Fixed,
        Node::Hole { gen, .. } => Val::Hole(gen_bytes(gen, rng)),
        Node::Seq(ns) => Val::Seq(ns.iter().map(|c| generate(c, rng)).collect()),
        Node::Repeat { node, min, max, .. } => {
            let count = length(rng, *min, *max);
            Val::Repeat((0..count).map(|_| generate(node, rng)).collect())
        }
        Node::Choice(ns) => {
            let i = rng.below(ns.len());
            Val::Choice(i, Box::new(generate(&ns[i], rng)))
        }
        Node::Named { node, .. } => Val::Named(Box::new(generate(node, rng))),
        Node::Derived { .. } => Val::Derived(None),
    }
}

/// A position in a value tree: child indexes (Choice and Named have one child, index 0).
type At = Vec<usize>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Hole,
    Repeat,
    Choice,
    Derived,
}

fn positions(n: &Node, v: &Val, at: &mut At, kind: Kind, out: &mut Vec<At>) {
    let here = match (n, v) {
        (Node::Hole { .. }, Val::Hole(_)) => kind == Kind::Hole,
        (Node::Repeat { .. }, Val::Repeat(_)) => kind == Kind::Repeat,
        (Node::Choice(_), Val::Choice(..)) => kind == Kind::Choice,
        (Node::Derived { .. }, Val::Derived(_)) => kind == Kind::Derived,
        _ => false,
    };
    if here {
        out.push(at.clone());
    }
    match (n, v) {
        (Node::Seq(ns), Val::Seq(vs)) => {
            for (i, (n, v)) in ns.iter().zip(vs).enumerate() {
                at.push(i);
                positions(n, v, at, kind, out);
                at.pop();
            }
        }
        (Node::Repeat { node, .. }, Val::Repeat(vs)) => {
            for (i, v) in vs.iter().enumerate() {
                at.push(i);
                positions(node, v, at, kind, out);
                at.pop();
            }
        }
        (Node::Choice(ns), Val::Choice(i, v)) => {
            if let Some(n) = ns.get(*i) {
                at.push(0);
                positions(n, v, at, kind, out);
                at.pop();
            }
        }
        (Node::Named { node, .. }, Val::Named(v)) => {
            at.push(0);
            positions(node, v, at, kind, out);
            at.pop();
        }
        _ => {}
    }
}

/// The node and value at a position.
fn at_mut<'a>(
    mut n: &'a Node,
    mut v: &'a mut Val,
    at: &[usize],
) -> Option<(&'a Node, &'a mut Val)> {
    for &i in at {
        let (next_n, next_v) = match (n, v) {
            (Node::Seq(ns), Val::Seq(vs)) => (ns.get(i)?, vs.get_mut(i)?),
            (Node::Repeat { node, .. }, Val::Repeat(vs)) => (node.as_ref(), vs.get_mut(i)?),
            (Node::Choice(ns), Val::Choice(c, v)) => (ns.get(*c)?, v.as_mut()),
            (Node::Named { node, .. }, Val::Named(v)) => (node.as_ref(), v.as_mut()),
            _ => return None,
        };
        n = next_n;
        v = next_v;
    }
    Some((n, v))
}

fn mutate_bytes(b: &mut Vec<u8>, rng: &mut Rng) {
    match rng.below(5) {
        0 if !b.is_empty() => {
            let i = rng.below(b.len());
            b[i] ^= 1 << rng.below(8);
        }
        1 => {
            let i = rng.below(b.len() + 1);
            b.insert(i, rng.next_u64() as u8);
        }
        2 if !b.is_empty() => {
            let i = rng.below(b.len());
            let n = 1 + rng.below((b.len() - i).min(8));
            b.drain(i..i + n);
        }
        3 => {
            let i = rng.below(b.len() + 1);
            let extra = interesting(rng);
            b.splice(i..i, extra);
        }
        _ if !b.is_empty() && b.len() < 1 << 16 => {
            let i = rng.below(b.len());
            let n = 1 + rng.below((b.len() - i).min(32));
            let chunk = b[i..i + n].to_vec();
            b.splice(i..i, chunk);
        }
        _ => b.push(rng.next_u64() as u8),
    }
}

/// One mutation within the layout: a hole's bytes, a repeat's count, a choice, or (rarely) a
/// derived field's value, which breaks the framing on purpose.
pub fn mutate(n: &Node, v: &mut Val, rng: &mut Rng) {
    let kind = match rng.below(100) {
        0..=59 => Kind::Hole,
        60..=79 => Kind::Repeat,
        80..=94 => Kind::Choice,
        _ => Kind::Derived,
    };
    let mut found = Vec::new();
    positions(n, v, &mut Vec::new(), kind, &mut found);
    if found.is_empty() && kind != Kind::Hole {
        positions(n, v, &mut Vec::new(), Kind::Hole, &mut found);
    }
    if found.is_empty() {
        return;
    }
    let at = found[rng.below(found.len())].clone();
    let Some((node, val)) = at_mut(n, v, &at) else {
        return;
    };
    match (node, val) {
        (Node::Hole { gen, .. }, Val::Hole(b)) => {
            if rng.chance(50) {
                *b = gen_bytes(gen, rng);
            } else {
                mutate_bytes(b, rng);
            }
        }
        (Node::Repeat { node, max, .. }, Val::Repeat(items)) => match rng.below(3) {
            0 if !items.is_empty() => {
                let i = rng.below(items.len());
                items.remove(i);
            }
            1 if !items.is_empty() && items.len() < (*max).max(1) * 4 => {
                let i = rng.below(items.len());
                let copy = items[i].clone();
                items.insert(i, copy);
            }
            _ => {
                let i = rng.below(items.len() + 1);
                items.insert(i, generate(node, rng));
            }
        },
        (Node::Choice(ns), Val::Choice(i, inner)) => {
            *i = rng.below(ns.len());
            **inner = generate(&ns[*i], rng);
        }
        (Node::Derived { .. }, Val::Derived(c)) => {
            *c = Some(if rng.chance(50) {
                interesting(rng)
            } else {
                IntEnc::Decimal.encode(rng.next_u64() % 100_000)
            });
        }
        _ => {}
    }
}

/// Smaller inputs that still fail the same way, keeping the layout: drop repeat items, empty
/// or halve holes, restore corrupted derived fields. Bounded by `limit` evaluations.
pub fn shrink(n: &Node, v: &Val, limit: usize, still_fails: &mut dyn FnMut(&[u8]) -> bool) -> Val {
    let mut best = v.clone();
    let mut best_len = render(n, &best).len();
    let mut tries = 0;
    let mut progress = true;
    while progress && tries < limit {
        progress = false;
        let mut candidates = Vec::new();
        for kind in [Kind::Repeat, Kind::Hole, Kind::Derived] {
            let mut found = Vec::new();
            positions(n, &best, &mut Vec::new(), kind, &mut found);
            for at in found {
                let item_counts = match at_mut(n, &mut best.clone(), &at) {
                    Some((_, Val::Repeat(items))) => items.len(),
                    Some((_, Val::Hole(b))) => b.len(),
                    _ => 1,
                };
                for step in 0..item_counts.min(8) {
                    let mut c = best.clone();
                    let Some((_, val)) = at_mut(n, &mut c, &at) else {
                        continue;
                    };
                    match val {
                        Val::Repeat(items) if step < items.len() => {
                            items.remove(step);
                        }
                        Val::Hole(b) => match step {
                            0 => b.clear(),
                            1 => b.truncate(b.len() / 2),
                            2 => {
                                b.drain(..b.len() / 2);
                            }
                            s if s - 3 < b.len() => {
                                b.remove(s - 3);
                            }
                            _ => continue,
                        },
                        Val::Derived(d) if d.is_some() => *d = None,
                        _ => continue,
                    }
                    candidates.push(c);
                }
            }
        }
        for c in candidates {
            if tries >= limit {
                break;
            }
            let bytes = render(n, &c);
            if bytes.len() >= best_len {
                continue;
            }
            tries += 1;
            if still_fails(&bytes) {
                best_len = bytes.len();
                best = c;
                progress = true;
                break;
            }
        }
    }
    best
}

#[derive(Debug, Clone)]
struct Panic {
    message: String,
    file: Option<String>,
    line: Option<u32>,
}

static LAST_PANIC: Mutex<Option<Panic>> = Mutex::new(None);

fn install_hook() {
    std::panic::set_hook(Box::new(|info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        *LAST_PANIC.lock().unwrap_or_else(|e| e.into_inner()) = Some(Panic {
            message,
            file: info.location().map(|l| l.file().replace('\\', "/")),
            line: info.location().map(|l| l.line()),
        });
    }));
}

fn exec(run: fn(&[u8]), bytes: &[u8]) -> Option<Panic> {
    *LAST_PANIC.lock().unwrap_or_else(|e| e.into_inner()) = None;
    match std::panic::catch_unwind(|| run(bytes)) {
        Ok(()) => None,
        Err(_) => Some(
            LAST_PANIC
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .unwrap_or(Panic {
                    message: "panic".into(),
                    file: None,
                    line: None,
                }),
        ),
    }
}

fn preview(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(400)]);
    text.chars()
        .map(|c| if c.is_control() && c != '\n' { '·' } else { c })
        .collect()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn finding(
    kind: &'static str,
    p: Option<&Panic>,
    message: String,
    input: &[u8],
    original: usize,
    framing: bool,
) -> Finding {
    Finding {
        kind,
        message,
        file: p.and_then(|p| p.file.clone()),
        line: p.and_then(|p| p.line),
        input_hex: hex(input),
        input_text: preview(input),
        original_len: original,
        framing_broken: framing,
        hits: 1,
    }
}

/// Fuzz one target within the budget. A hang prints the report (with the hang) to stdout and
/// exits the process with status 3; everything else returns the report.
pub fn fuzz(target: &Target, budget: &Budget, inflight: Option<&Path>) -> Report {
    install_hook();
    let layout = (target.layout)();
    let report = Arc::new(Mutex::new(Report {
        target: target.name.into(),
        system: target.system.into(),
        stitch: target.stitch.map(Into::into),
        seed: budget.seed,
        engine: "structured",
        ..Report::default()
    }));
    if let Err(e) = layout::check(&layout) {
        panic!("target {}: invalid layout: {e}", target.name);
    }
    let started = Instant::now();
    let exec_start = Arc::new(AtomicU64::new(0));
    let execs = Arc::new(AtomicU64::new(0));
    let current = Arc::new(Mutex::new(Vec::<u8>::new()));
    {
        let (exec_start, current, report, execs) = (
            exec_start.clone(),
            current.clone(),
            report.clone(),
            execs.clone(),
        );
        let hang_ms = budget.hang_ms;
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(50));
            let s = exec_start.load(Ordering::Acquire);
            let now = started.elapsed().as_millis() as u64 + 1;
            if s != 0 && now.saturating_sub(s) > hang_ms {
                let input = current.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let mut r = report.lock().unwrap_or_else(|e| e.into_inner()).clone();
                r.seconds = started.elapsed().as_secs_f64();
                r.execs = execs.load(Ordering::Acquire);
                r.findings.push(finding(
                    "hang",
                    None,
                    format!("one execution ran longer than {hang_ms} ms"),
                    &input,
                    input.len(),
                    false,
                ));
                println!("{}", serde_json::to_string(&r).unwrap_or_default());
                std::process::exit(3);
            }
        });
    }

    let mut rng = Rng::new(budget.seed);
    let mut corpus: Vec<Val> = (0..16).map(|_| generate(&layout, &mut rng)).collect();
    while started.elapsed().as_secs_f64() < budget.seconds
        && execs.load(Ordering::Acquire) < budget.max_execs
    {
        let mut v = corpus[rng.below(corpus.len())].clone();
        for _ in 0..1 + rng.below(4) {
            mutate(&layout, &mut v, &mut rng);
        }
        let bytes = render(&layout, &v);
        if let Some(path) = inflight {
            let _ = std::fs::write(path, &bytes);
        }
        *current.lock().unwrap_or_else(|e| e.into_inner()) = bytes.clone();
        exec_start.store(started.elapsed().as_millis() as u64 + 1, Ordering::Release);
        let outcome = exec(target.run, &bytes);
        exec_start.store(0, Ordering::Release);
        execs.fetch_add(1, Ordering::AcqRel);
        match outcome {
            None => {
                if rng.chance(6) {
                    if corpus.len() < 256 {
                        corpus.push(v);
                    } else {
                        let i = rng.below(corpus.len());
                        corpus[i] = v;
                    }
                }
            }
            Some(p) => {
                let mut r = report.lock().unwrap_or_else(|e| e.into_inner());
                let same = |f: &Finding| {
                    f.file == p.file
                        && f.line == p.line
                        && (p.file.is_some() || f.message == p.message)
                };
                if let Some(f) = r.findings.iter_mut().find(|f| same(f)) {
                    f.hits += 1;
                    continue;
                }
                drop(r);
                let small = shrink(&layout, &v, 300, &mut |b| {
                    exec(target.run, b).is_some_and(|q| q.file == p.file && q.line == p.line)
                });
                let small_bytes = render(&layout, &small);
                let f = finding(
                    "panic",
                    Some(&p),
                    p.message.clone(),
                    &small_bytes,
                    bytes.len(),
                    small.framing_broken(),
                );
                report
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .findings
                    .push(f);
            }
        }
    }
    let mut r = report.lock().unwrap_or_else(|e| e.into_inner()).clone();
    r.execs = execs.load(Ordering::Acquire);
    r.seconds = started.elapsed().as_secs_f64();
    r
}

#[cfg(test)]
mod tests {
    use super::layout::*;
    use super::*;

    fn http_like() -> Node {
        seq([
            fixed("GET /"),
            hole("path", Gen::text("abc/", 0, 8)),
            fixed(" HTTP/1.1\r\nContent-Length: "),
            derived("body", Derive::Length, IntEnc::Decimal),
            fixed("\r\n\r\n"),
            named("body", hole("body", Gen::Bytes { min: 0, max: 32 })),
        ])
    }

    #[test]
    fn mutations_keep_fixed_bytes_and_framing() {
        let l = http_like();
        let mut rng = Rng::new(7);
        let mut v = generate(&l, &mut rng);
        for _ in 0..2000 {
            mutate(&l, &mut v, &mut rng);
            let b = render(&l, &v);
            assert!(b.starts_with(b"GET /"));
            let text = String::from_utf8_lossy(&b);
            let body_at = b.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            if !v.framing_broken() {
                let len: usize = text
                    .split("Content-Length: ")
                    .nth(1)
                    .unwrap()
                    .split("\r\n")
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                assert_eq!(len, b.len() - body_at, "length follows the body");
            }
        }
    }

    fn panics_on_zz(b: &[u8]) {
        if b.windows(2).any(|w| w == b"zz") {
            panic!("found zz");
        }
    }

    #[test]
    fn finds_shrinks_and_dedupes_a_panic() {
        let target = Target {
            name: "t",
            system: "sys.t",
            stitch: None,
            summary: "",
            layout: || {
                seq([
                    fixed("<"),
                    repeat(hole("w", Gen::text("xyz", 1, 4)), 0, 6, ","),
                    fixed(">"),
                ])
            },
            run: panics_on_zz,
        };
        let r = fuzz(
            &target,
            &Budget {
                seconds: 5.0,
                max_execs: 20_000,
                hang_ms: 2000,
                seed: 3,
            },
            None,
        );
        assert_eq!(r.findings.len(), 1, "{:?}", r.findings);
        let f = &r.findings[0];
        assert_eq!(f.kind, "panic");
        assert!(f.file.as_deref().unwrap().ends_with("pw-fuzz/src/lib.rs"));
        assert_eq!(f.input_text, "<zz>", "shrunk to the smallest failing input");
        assert!(f.hits > 1);
    }
}

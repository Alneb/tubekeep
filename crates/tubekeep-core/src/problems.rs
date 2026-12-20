//! What went wrong outside a page request (a refresh, a notification, a backup, yt-dlp): printed to the server's
//! log as before, and also kept here, the newest [`KEEP`], so the web UI can show it (`GET /api/v1/problems`).
//! Before this, such failures reached only `podman logs`.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// How many problems are kept (in memory: a restart starts empty; the log keeps everything).
pub const KEEP: usize = 200;

/// One reported problem. `seq` grows by one per report, so "new since I last looked" is `seq > seen`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Problem {
    pub seq: u64,
    /// Unix seconds.
    pub at: i64,
    /// The part of tubekeep it came from: `jellyfin`, `notify`, `yt-dlp`, …
    pub source: String,
    pub text: String,
    /// More lines (yt-dlp's own ERROR/WARNING lines), shown folded. A line repeated is kept once, with "(×N)".
    pub detail: Vec<String>,
    /// How many times this same problem (same source and text) was reported; `at` is the latest.
    pub count: u32,
    /// Unix seconds of the first of them.
    pub first_at: i64,
}

/// yt-dlp warnings that say nothing about why a call failed (they appear on calls that work too): left out of the
/// page, still in the server's log.
const HARMLESS: &[&str] = &[
    "no title found in player responses",
    "falling back to title from initial data",
    "incomplete data received",
    "no impersonate target is available",
    "formats have been skipped as they are missing a url",
    "some formats may be missing",
    "some web client https formats have been skipped",
];

/// The detail lines worth showing: harmless warnings dropped, repeats folded into one line with "(×N)".
fn tidy_detail(detail: Vec<String>) -> Vec<String> {
    let mut out: Vec<(String, u32)> = Vec::new();
    for l in detail {
        let lower = l.to_lowercase();
        if l.starts_with("WARNING:") && HARMLESS.iter().any(|h| lower.contains(h)) {
            continue;
        }
        match out.iter_mut().find(|(x, _)| *x == l) {
            Some((_, n)) => *n += 1,
            None => out.push((l, 1)),
        }
    }
    out.into_iter().map(|(l, n)| if n > 1 { format!("{l} (×{n})") } else { l }).collect()
}

struct Log {
    seq: u64,
    items: VecDeque<Problem>,
}

static LOG: Mutex<Log> = Mutex::new(Log { seq: 0, items: VecDeque::new() });

/// Prints `[source] text` (and the detail lines) to stderr and keeps the problem.
pub fn report(source: &str, text: impl Into<String>, detail: Vec<String>) {
    let text = text.into();
    eprintln!("[{source}] {text}");
    for l in &detail {
        eprintln!("[{source}]   {l}");
    }
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let detail = tidy_detail(detail);
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    log.seq += 1;
    let seq = log.seq;
    // The same problem again (a run stopped the same way, a notification failing each time) is one entry that
    // counts, moved to the top: the page lists what is wrong, not every time it was said.
    let (count, first_at) = match log.items.iter().position(|p| p.source == source && p.text == text) {
        Some(i) => log.items.remove(i).map_or((1, at), |p| (p.count + 1, p.first_at)),
        None => (1, at),
    };
    log.items.push_back(Problem { seq, at, source: source.to_owned(), text, detail, count, first_at });
    while log.items.len() > KEEP {
        log.items.pop_front();
    }
}

/// The kept problems, newest first.
pub fn list() -> Vec<Problem> {
    LOG.lock().unwrap_or_else(PoisonError::into_inner).items.iter().rev().cloned().collect()
}

/// The newest problem's `seq` (0: none since the start).
pub fn latest() -> u64 {
    LOG.lock().unwrap_or_else(PoisonError::into_inner).seq
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The log is one for the process: tests that read it whole take turns.
    static TURN: Mutex<()> = Mutex::new(());

    #[test]
    fn keeps_the_newest_first_and_caps() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let before = latest();
        for i in 0..(KEEP + 5) {
            report("test", format!("p{i}"), vec![]);
        }
        let all = list();
        assert_eq!(all.len(), KEEP);
        assert_eq!(latest(), before + (KEEP + 5) as u64);
        assert_eq!(all[0].text, format!("p{}", KEEP + 4));
        assert_eq!(all[0].seq, latest());
        assert!(all.windows(2).all(|w| w[0].seq > w[1].seq), "newest first");
    }

    #[test]
    fn the_same_problem_counts_and_harmless_lines_are_left_out() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let line = |s: &str| s.to_owned();
        for _ in 0..3 {
            report(
                "fold-test",
                "-J x failed: bot",
                vec![
                    line("WARNING: [youtube] No title found in player responses; falling back"),
                    line("WARNING: [youtube] The provided YouTube account cookies are no longer valid."),
                    line("WARNING: [youtube] The provided YouTube account cookies are no longer valid."),
                    line("ERROR: [youtube] x: Sign in to confirm you're not a bot."),
                ],
            );
        }
        let mine: Vec<Problem> = list().into_iter().filter(|p| p.source == "fold-test").collect();
        assert_eq!(mine.len(), 1, "one entry");
        assert_eq!(mine[0].count, 3);
        assert_eq!(
            mine[0].detail,
            [
                "WARNING: [youtube] The provided YouTube account cookies are no longer valid. (×2)",
                "ERROR: [youtube] x: Sign in to confirm you're not a bot."
            ]
        );
    }
}

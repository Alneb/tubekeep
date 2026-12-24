//! What went wrong outside a page request (a refresh, a notification, a backup, yt-dlp): printed to the server's
//! log as before, and also kept here, the newest [`KEEP`], so the web UI can show it (`GET /api/v1/problems`).
//! Before this, such failures reached only `podman logs`. With [`keep_in`] (the server does it at start) they are
//! also kept in a file, so a restart (an image update) does not lose what went wrong overnight.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// How many problems are kept (the log keeps everything).
pub const KEEP: usize = 200;

/// One reported problem. `seq` grows by one per report, so "new since I last looked" is `seq > seen`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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
    /// Unix seconds since when it works again; none: not known to be over.
    #[serde(default)]
    pub solved_at: Option<i64>,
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
    /// The file they are kept in, if any.
    file: Option<PathBuf>,
}

static LOG: Mutex<Log> = Mutex::new(Log { seq: 0, items: VecDeque::new(), file: None });

/// Keeps the problems in `file` from now on, and takes back those it holds (a restart's earlier problems). A file
/// that cannot be read is started afresh (it holds nothing that is not also in the server's log).
pub fn keep_in(file: &Path) {
    let kept: Vec<Problem> = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let mut items: VecDeque<Problem> = kept.into_iter().collect();
    items.extend(log.items.drain(..)); // reported before the file was named
    while items.len() > KEEP {
        items.pop_front();
    }
    log.seq = log.seq.max(items.iter().map(|p| p.seq).max().unwrap_or(0));
    log.items = items;
    log.file = Some(file.to_owned());
    save(&log);
}

/// Writes the kept problems to their file (a new file renamed over the old: never half written).
fn save(log: &Log) {
    let Some(file) = &log.file else { return };
    let tmp = file.with_extension("json.new");
    let body = serde_json::to_vec(&log.items).unwrap_or_default();
    if let Err(e) = std::fs::write(&tmp, body).and_then(|()| std::fs::rename(&tmp, file)) {
        eprintln!("[problems] not kept in {}: {e}", file.display());
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Marks the problems of `source` whose text `over` accepts as solved: what failed works again. Reported once more,
/// a problem is open again.
pub fn solve(source: &str, over: impl Fn(&str) -> bool) {
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let mut changed = false;
    for p in log.items.iter_mut().filter(|p| p.source == source && p.solved_at.is_none() && over(&p.text)) {
        p.solved_at = Some(now());
        changed = true;
    }
    if changed {
        save(&log);
    }
}

/// Prints `[source] text` (and the detail lines) to stderr and keeps the problem.
pub fn report(source: &str, text: impl Into<String>, detail: Vec<String>) {
    let text = text.into();
    eprintln!("[{source}] {text}");
    for l in &detail {
        eprintln!("[{source}]   {l}");
    }
    let at = now();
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
    log.items.push_back(Problem { seq, at, source: source.to_owned(), text, detail, count, first_at, solved_at: None });
    while log.items.len() > KEEP {
        log.items.pop_front();
    }
    save(&log);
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

    #[test]
    fn solved_until_it_happens_again() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let state = || -> Vec<(String, bool)> {
            list().into_iter().filter(|p| p.source == "solve-test").map(|p| (p.text, p.solved_at.is_some())).collect()
        };
        report("solve-test", "a", vec![]);
        report("solve-test", "b", vec![]);
        report("other-test", "a", vec![]);
        solve("solve-test", |t| t == "a");
        assert_eq!(state(), [("b".to_owned(), false), ("a".to_owned(), true)]);
        assert!(list().iter().any(|p| p.source == "other-test" && p.solved_at.is_none()), "another part's stays");
        report("solve-test", "a", vec![]);
        assert_eq!(state(), [("a".to_owned(), false), ("b".to_owned(), false)], "open again");
        // A file from before `solved_at` is still read.
        let old = r#"{"seq":1,"at":2,"source":"s","text":"t","detail":[],"count":1,"first_at":2}"#;
        assert_eq!(serde_json::from_str::<Problem>(old).expect("old").solved_at, None);
    }

    #[test]
    fn problems_kept_in_a_file_come_back_after_a_restart() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("problems.json");
        keep_in(&file);
        report("test", "kept over a restart", vec!["detail".into()]);
        let seq = latest();
        // A restart: the memory is empty, the file is not.
        {
            let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
            *log = Log { seq: 0, items: VecDeque::new(), file: None };
        }
        keep_in(&file);
        let back = list();
        assert_eq!((back[0].text.as_str(), back[0].detail.clone()), ("kept over a restart", vec!["detail".to_owned()]));
        assert_eq!(latest(), seq, "the numbering goes on, so \"new since I looked\" still holds");
        std::fs::write(&file, "not json").expect("spoil");
        keep_in(&file); // a spoiled file is no failure
        LOG.lock().unwrap_or_else(PoisonError::into_inner).file = None;
    }
}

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
    /// More lines (yt-dlp's own ERROR/WARNING lines), shown folded.
    pub detail: Vec<String>,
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
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    log.seq += 1;
    let seq = log.seq;
    log.items.push_back(Problem { seq, at, source: source.to_owned(), text, detail });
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

    #[test]
    fn keeps_the_newest_first_and_caps() {
        let before = latest();
        for i in 0..(KEEP + 5) {
            report("test", format!("p{i}"), vec![]);
        }
        let all = list();
        assert_eq!(all.len(), KEEP);
        assert_eq!(latest(), before + (KEEP + 5) as u64);
        assert_eq!(all[0].text, format!("p{}", KEEP + 4));
        assert_eq!(all[0].seq, latest());
        assert!(all.windows(2).all(|w| w[0].seq == w[1].seq + 1));
    }
}

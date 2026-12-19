//! Keeps the transcript index (`full:` search) in step with the subtitle files: reads the `.vtt` of every
//! track that is new or changed since it was last read (size and time), and drops what went away. Cheap when
//! nothing changed (one `stat` per track), so it runs after every download run, at start and after a rebuild.

use serde::Serialize;
use std::collections::HashSet;
use std::time::UNIX_EPOCH;
use tubekeep_files::Library;
use tubekeep_files::subs::{SourceFormat, parse};
use tubekeep_store::Store;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TranscriptReport {
    /// Tracks read (new or changed).
    pub indexed: usize,
    /// Lines those tracks had.
    pub lines: usize,
    /// Tracks already up to date.
    pub unchanged: usize,
    /// Tracks dropped (their video or file went away).
    pub dropped: usize,
    /// `<file>: <why>` for tracks that could not be read; they are tried again next time.
    pub failed: Vec<String>,
}

/// One track's lines, tried again while another connection holds the database (a busy page, a checkpoint):
/// a pass that gave up on the first "locked" started over from the top at the next poke.
fn put_patiently(store: &Store, t: &tubekeep_store::TranscriptTrack, size: i64, mtime: i64, lines: &[(u64, String)]) -> Result<(), String> {
    let mut attempt = 1;
    loop {
        match store.transcript_put(t, size, mtime, lines) {
            Ok(()) => return Ok(()),
            Err(e) if e.is_busy() && attempt < 10 => std::thread::sleep(std::time::Duration::from_secs(2)),
            Err(e) => return Err(e.to_string()),
        }
        attempt += 1;
    }
}

/// One pass. `stop` is asked between tracks, so a long first pass can be interrupted (it resumes next time).
pub fn index_transcripts(lib: &Library, store: &Store, stop: &dyn Fn() -> bool) -> Result<TranscriptReport, String> {
    let tracks = store.transcript_tracks().map_err(|e| e.to_string())?;
    let indexed = store.transcripts_indexed().map_err(|e| e.to_string())?;
    let mut report = TranscriptReport::default();
    let wanted: HashSet<(String, String)> = tracks.iter().map(|t| (t.video_id.clone(), t.label.clone())).collect();
    report.dropped = store.transcripts_prune(&wanted).map_err(|e| e.to_string())?;
    for t in &tracks {
        if stop() {
            break;
        }
        let path = lib.root.join(&t.vtt);
        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(e) => {
                report.failed.push(format!("{}: {e}", t.vtt));
                continue;
            }
        };
        let size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
        let mtime =
            meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        if indexed.get(&(t.video_id.clone(), t.label.clone())) == Some(&(size, mtime)) {
            report.unchanged += 1;
            continue;
        }
        let lines = match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse(SourceFormat::Vtt, &text).map_err(|e| e.to_string()))
        {
            Ok(cues) => lines(cues.into_iter().map(|c| (c.start_ms, c.text))),
            Err(e) => {
                report.failed.push(format!("{}: {e}", t.vtt));
                continue;
            }
        };
        put_patiently(store, t, size, mtime, &lines)?;
        report.indexed += 1;
        // A breath between tracks: the web pages and the runner write to the same file, and the first pass
        // writes for minutes on end.
        std::thread::sleep(std::time::Duration::from_millis(5));
        report.lines += lines.len();
    }
    Ok(report)
}

/// Cues as search lines: one line each (a cue's line breaks are layout), empty ones and a repeat of the
/// line before (rolling captions) left out.
pub fn lines(cues: impl Iterator<Item = (u64, String)>) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = Vec::new();
    for (start, text) in cues {
        let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if one.is_empty() || out.last().is_some_and(|(_, prev)| *prev == one) {
            continue;
        }
        out.push((start, one));
    }
    out
}

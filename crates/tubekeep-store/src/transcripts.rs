//! The transcript index: every line of the subtitles, searchable (`full:` in the search box, as in
//! TubeArchivist). The files stay the truth: what is indexed is recorded with the file's size and time, so
//! the indexer (`tubekeep_jobs::index_transcripts`) reads only what is new or changed and drops what went
//! away. Per video and language one track is indexed: the written one, else the automatic one. It lives in its
//! own file (attached as `tr`, `crate::transcripts_path`), a cache the indexer can rebuild at any time.

use crate::browse::{Page, fts_match, like_anywhere};
use crate::{ROW_SELECT, Store, StoreError, VideoRow};
use rusqlite::types::Value as Sql;
use rusqlite::{OptionalExtension, params};
use std::collections::{HashMap, HashSet};

/// `(video, label)` → the file's `(size, mtime)` when it was read.
pub type Indexed = HashMap<(String, String), (i64, i64)>;

/// A track the index should hold, with where its `.vtt` is (relative to the library root).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptTrack {
    pub video_id: String,
    /// `en` or `en.auto`.
    pub label: String,
    pub lang: String,
    pub auto: bool,
    /// `<channel dir>/<stem>.<label>.vtt`
    pub vtt: String,
}

/// One line found: the video, where in it, and the line.
#[derive(Debug, Clone, PartialEq)]
pub struct CueHit {
    pub video: VideoRow,
    pub start_ms: u64,
    pub text: String,
    pub lang: String,
    pub auto: bool,
}

/// What `full:` asks for besides the words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CueFilter {
    pub terms: Vec<String>,
    /// The language's start (`en` finds `en`, `en-GB`).
    pub lang: Option<String>,
    /// `Some(true)`: only automatic captions; `Some(false)`: only written ones.
    pub auto: Option<bool>,
    pub channel_words: Vec<String>,
}

/// With more matching lines than this, `full:` lists the newest instead of rating them all.
const RANK_AT_MOST: i64 = 50_000;

/// Tracks the index should hold: what tubekeep could convert, the automatic one only without a written one.
const WANTED: &str = "s.converted = 1 AND (s.auto = 0 OR NOT EXISTS (
                SELECT 1 FROM subtitles m WHERE m.video_id = s.video_id AND m.lang = s.lang AND m.auto = 0 AND m.converted = 1))";

impl Store {
    /// How many tracks [`Store::transcript_tracks`] lists.
    pub fn transcript_tracks_count(&self) -> Result<usize, StoreError> {
        let n: i64 = self.db.query_row(&format!("SELECT count(*) FROM subtitles s WHERE {WANTED}"), [], |r| r.get(0))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// The tracks to index: per video and language, the written track, else the automatic one (only tracks
    /// tubekeep could convert have a `.vtt`).
    pub fn transcript_tracks(&self) -> Result<Vec<TranscriptTrack>, StoreError> {
        let mut st = self.db.prepare(&format!(
            "SELECT s.video_id, s.lang, s.auto, c.dir || '/' || v.stem FROM subtitles s
             JOIN videos v ON v.id = s.video_id JOIN channels c ON c.id = v.channel_id
             WHERE {WANTED} ORDER BY s.video_id, s.lang"
        ))?;
        let rows =
            st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?, r.get::<_, String>(3)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (video_id, lang, auto, base) = row?;
            let label = if auto { format!("{lang}.auto") } else { lang.clone() };
            out.push(TranscriptTrack { vtt: format!("{base}.{label}.vtt"), video_id, label, lang, auto });
        }
        Ok(out)
    }

    /// What is indexed: `(video, label)` → the file's `(size, mtime)` when it was read.
    pub fn transcripts_indexed(&self) -> Result<Indexed, StoreError> {
        let mut st = self.db.prepare("SELECT video_id, label, size, mtime FROM tr.tracks")?;
        let rows = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Replaces one track's lines. `cues`: `(start in ms, text)`.
    pub fn transcript_put(&self, t: &TranscriptTrack, size: i64, mtime: i64, cues: &[(u64, String)]) -> Result<(), StoreError> {
        let tx = self.write_tx()?;
        drop_track(&tx, &t.video_id, &t.label)?;
        tx.execute(
            "INSERT INTO tr.tracks (video_id, label, lang, auto, size, mtime, lines, first_row, last_row)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, -1)",
            params![t.video_id, t.label, t.lang, t.auto, size, mtime, i64::try_from(cues.len()).unwrap_or(i64::MAX)],
        )?;
        let track = tx.last_insert_rowid();
        // A track's lines go in together, so their rowids are one range: deleting by range is quick, where a
        // filter on an unindexed column would read the whole table.
        let (mut first, mut last) = (0_i64, -1_i64);
        {
            let mut ins = tx.prepare("INSERT INTO tr.cues (text, track, start_ms) VALUES (?1, ?2, ?3)")?;
            for (i, (start, text)) in cues.iter().enumerate() {
                let row = ins.insert(params![text, track, i64::try_from(*start).unwrap_or(i64::MAX)])?;
                if i == 0 {
                    first = row;
                }
                last = row;
            }
        }
        tx.execute("UPDATE tr.tracks SET first_row = ?1, last_row = ?2 WHERE id = ?3", params![first, last, track])?;
        tx.commit()?;
        Ok(())
    }

    /// Drops every indexed track not in `keep` (the video or the track went away). Returns how many.
    pub fn transcripts_prune(&self, keep: &HashSet<(String, String)>) -> Result<usize, StoreError> {
        let gone: Vec<(String, String)> = self.transcripts_indexed()?.into_keys().filter(|k| !keep.contains(k)).collect();
        let tx = self.write_tx()?;
        for (v, l) in &gone {
            drop_track(&tx, v, l)?;
        }
        tx.commit()?;
        Ok(gone.len())
    }

    /// Lines matching `f`, best first, `limit` of them from `offset`, and how many there are in all.
    pub fn find_cues(&self, f: &CueFilter, offset: usize, limit: usize) -> Result<Page<CueHit>, StoreError> {
        let Some(m) = fts_match(&f.terms) else { return Ok(Page { items: Vec::new(), total: 0 }) };
        let mut wheres = Vec::new();
        let mut args = vec![Sql::Text(m)];
        if let Some(l) = &f.lang {
            args.push(Sql::Text(l.to_lowercase()));
            let n = args.len();
            wheres.push(format!(
                "(lower(t.lang) = ?{n} OR lower(t.lang) LIKE ?{n} || '-%' OR lower(t.lang) LIKE ?{n} || '\\_%' ESCAPE '\\')"
            ));
        }
        if let Some(a) = f.auto {
            args.push(Sql::Integer(i64::from(a)));
            wheres.push(format!("t.auto = ?{}", args.len()));
        }
        let mut join = String::new();
        if !f.channel_words.is_empty() {
            join.push_str(" JOIN videos v ON v.id = t.video_id JOIN channels c ON c.id = v.channel_id");
            for w in &f.channel_words {
                args.push(Sql::Text(like_anywhere(w)));
                wheres.push(format!("c.name LIKE ?{} ESCAPE '\\'", args.len()));
            }
        }
        // Which lines match comes from the word index alone, and which track a line belongs to from its number (a
        // track's lines are one range): the lines themselves are read only for the page shown.
        let narrow = if wheres.is_empty() {
            String::new()
        } else {
            format!(
                " AND (SELECT a.id FROM tr.tracks a WHERE a.first_row <= cues.rowid ORDER BY a.first_row DESC LIMIT 1)
                   IN (SELECT t.id FROM tr.tracks t{join} WHERE {})",
                wheres.join(" AND ")
            )
        };
        let total: i64 = self.db.query_row(
            &format!("SELECT count(*) FROM tr.cues WHERE cues MATCH ?1{narrow}"),
            rusqlite::params_from_iter(args.iter()),
            |r| r.get(0),
        )?;
        args.push(Sql::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        args.push(Sql::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));
        let (nl, no) = (args.len() - 1, args.len());
        // Rating every line that holds a very common word takes seconds and tells them apart by length only: then
        // the lines indexed last come first.
        let (rank, order) = if total > RANK_AT_MOST { ("0", "rowid DESC") } else { ("bm25(cues)", "k, rowid") };
        let mut st = self.db.prepare(&format!(
            "WITH h AS MATERIALIZED (SELECT rowid AS n, {rank} AS k FROM tr.cues WHERE cues MATCH ?1{narrow} ORDER BY {order} LIMIT ?{nl} OFFSET ?{no})
             SELECT t.video_id, f.start_ms, f.text, t.lang, t.auto FROM h JOIN tr.cues f ON f.rowid = h.n JOIN tr.tracks t ON t.id = f.track
             ORDER BY h.k, {}",
            if total > RANK_AT_MOST { "h.n DESC" } else { "h.n" }
        ))?;
        let raw: Vec<(String, i64, String, String, bool)> = st
            .query_map(rusqlite::params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<Result<_, _>>()?;
        let ids: Vec<String> = raw.iter().map(|r| r.0.clone()).collect::<HashSet<_>>().into_iter().collect();
        let mut videos: HashMap<String, VideoRow> = HashMap::new();
        for id in &ids {
            if let Some(v) = self.rows(&format!("{ROW_SELECT} WHERE v.id = ?1"), [id])?.into_iter().next() {
                videos.insert(id.clone(), v);
            }
        }
        let items = raw
            .into_iter()
            .filter_map(|(id, start, text, lang, auto)| {
                Some(CueHit { video: videos.get(&id)?.clone(), start_ms: u64::try_from(start).unwrap_or(0), text, lang, auto })
            })
            .collect();
        Ok(Page { items, total: usize::try_from(total).unwrap_or(0) })
    }

    /// How many tracks and lines are indexed.
    pub fn transcript_counts(&self) -> Result<(usize, usize), StoreError> {
        let (t, l): (i64, i64) =
            self.db.query_row("SELECT count(*), coalesce(sum(lines), 0) FROM tr.tracks", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok((usize::try_from(t).unwrap_or(0), usize::try_from(l).unwrap_or(0)))
    }
}

/// Removes one track's lines (by its rowid range) and its record.
pub(crate) fn drop_track(tx: &rusqlite::Connection, video: &str, label: &str) -> Result<(), StoreError> {
    let found: Option<(i64, i64, i64)> = tx
        .query_row("SELECT id, first_row, last_row FROM tr.tracks WHERE video_id = ?1 AND label = ?2", params![video, label], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    if let Some((id, a, b)) = found {
        tx.execute("DELETE FROM tr.cues WHERE rowid BETWEEN ?1 AND ?2", params![a, b])?;
        tx.execute("DELETE FROM tr.tracks WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Removes every track of a video (deleting or forgetting it).
pub(crate) fn drop_video(tx: &rusqlite::Connection, video: &str) -> Result<(), StoreError> {
    let labels: Vec<String> =
        tx.prepare("SELECT label FROM tr.tracks WHERE video_id = ?1")?.query_map([video], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for l in labels {
        drop_track(tx, video, &l)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::entry;
    use tubekeep_files::SubtitleFile;

    #[test]
    fn index_search_replace_prune() {
        let s = Store::open_in_memory().expect("open");
        let mut zoo = entry("jNQXAC9IVRw", "Me at the zoo", "20050424");
        zoo.subtitles = vec![
            SubtitleFile { lang: "en".into(), auto: false, original_ext: "json3".into(), converted: true },
            SubtitleFile { lang: "en".into(), auto: true, original_ext: "json3".into(), converted: true },
            SubtitleFile { lang: "de".into(), auto: true, original_ext: "json3".into(), converted: true },
            SubtitleFile { lang: "fr".into(), auto: false, original_ext: "srv3".into(), converted: false },
        ];
        s.upsert(&zoo).expect("upsert");
        s.upsert(&entry("dQw4w9WgXcQ", "Never gonna", "20091025")).expect("upsert");

        let tracks = s.transcript_tracks().expect("tracks");
        let labels: Vec<(&str, &str)> = tracks.iter().map(|t| (t.video_id.as_str(), t.label.as_str())).collect();
        assert_eq!(
            labels,
            [("dQw4w9WgXcQ", "en"), ("jNQXAC9IVRw", "de.auto"), ("jNQXAC9IVRw", "en")],
            "written beats automatic; unconverted left out"
        );
        assert_eq!(tracks[2].vtt, "jawed [UC4QobU6STFB0P71PMvOGN5A]/Me at the zoo [jNQXAC9IVRw].en.vtt");

        let line = |ms: u64, t: &str| (ms, t.to_owned());
        s.transcript_put(&tracks[2], 10, 1, &[line(0, "All right, so here we are"), line(4000, "in front of the elephants")]).expect("put");
        s.transcript_put(&tracks[1], 10, 1, &[line(1000, "Elefanten vor uns")]).expect("put");
        s.transcript_put(&tracks[0], 10, 1, &[line(5000, "never gonna give you up")]).expect("put");

        let f = |terms: &[&str]| CueFilter { terms: terms.iter().map(|t| (*t).to_owned()).collect(), ..Default::default() };
        let hits = s.find_cues(&f(&["elephant"]), 0, 10).expect("find");
        assert_eq!(
            (hits.total, hits.items[0].video.id.as_str(), hits.items[0].start_ms),
            (1, "jNQXAC9IVRw", 4000),
            "a word finds the longer ones"
        );
        assert_eq!(s.find_cues(&CueFilter { lang: Some("de".into()), ..f(&["elefanten"]) }, 0, 10).expect("de").total, 1);
        assert_eq!(s.find_cues(&CueFilter { auto: Some(false), ..f(&["elefanten"]) }, 0, 10).expect("manual").total, 0);
        assert_eq!(s.find_cues(&CueFilter { channel_words: vec!["nobody".into()], ..f(&["never"]) }, 0, 10).expect("channel").total, 0);
        assert_eq!(s.find_cues(&f(&["\"x\" OR NEAR("]), 0, 10).expect("safe").total, 0, "user input cannot break the syntax");

        // A changed file is read again: the old lines go.
        s.transcript_put(&tracks[2], 11, 2, &[line(0, "a new line")]).expect("again");
        assert_eq!(s.find_cues(&f(&["elephants"]), 0, 10).expect("gone").total, 0);
        assert_eq!(s.transcript_counts().expect("counts"), (3, 3));

        // Pruned when the track is no longer wanted; deleted with its video.
        let keep: HashSet<(String, String)> =
            [("jNQXAC9IVRw".to_owned(), "en".to_owned()), ("dQw4w9WgXcQ".to_owned(), "en".to_owned())].into();
        assert_eq!(s.transcripts_prune(&keep).expect("prune"), 1);
        assert_eq!(s.find_cues(&f(&["elefanten"]), 0, 10).expect("pruned").total, 0);
        assert!(s.video_delete(&"dQw4w9WgXcQ".parse().expect("id"), None).expect("delete"));
        assert_eq!(s.find_cues(&f(&["never"]), 0, 10).expect("deleted").total, 0);
        assert_eq!(s.transcript_counts().expect("counts"), (1, 1));
    }
}

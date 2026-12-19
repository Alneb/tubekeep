//! The background job that brings media files in line with the settings and SponsorBlock (the server's
//! `files` job): which videos to look at, and what each was last brought in line with.

use crate::{Store, StoreError};
use rusqlite::params;
use std::collections::HashMap;
use tubekeep_core::VideoId;

/// A video the job may have to rewrite: where its file is, and its SponsorBlock segments as stored (JSON).
#[derive(Debug, Clone, PartialEq)]
pub struct ConformSource {
    pub id: String,
    pub channel_dir: String,
    pub stem: String,
    pub media_ext: String,
    pub duration_s: Option<f64>,
    pub segments_json: Option<String>,
}

/// What the job recorded for a video.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ConformRow {
    pub inputs: Option<String>,
    pub error: Option<String>,
    pub failures: i64,
    pub retry_after: Option<String>,
}

impl Store {
    /// Every video with a media file, newest first.
    pub fn conform_sources(&self) -> Result<Vec<ConformSource>, StoreError> {
        let mut st = self.db.prepare(
            "SELECT v.id, c.dir, v.stem, v.media_ext, v.duration_s, s.segments
             FROM videos v JOIN channels c ON c.id = v.channel_id LEFT JOIN sponsorblock s ON s.video_id = v.id
             WHERE v.media_ext IS NOT NULL ORDER BY v.added_at DESC, v.id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(ConformSource {
                id: r.get(0)?,
                channel_dir: r.get(1)?,
                stem: r.get(2)?,
                media_ext: r.get(3)?,
                duration_s: r.get::<_, Option<i64>>(4)?.map(|d| d as f64),
                segments_json: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// What the job recorded, per video id.
    pub fn conform_rows(&self) -> Result<HashMap<String, ConformRow>, StoreError> {
        let mut st = self.db.prepare("SELECT video_id, inputs, error, failures, retry_after FROM file_conform")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, ConformRow { inputs: r.get(1)?, error: r.get(2)?, failures: r.get(3)?, retry_after: r.get(4)? }))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The file is in line with `inputs` (rewritten, or found so); a new extension goes into the index too.
    pub fn conform_done(&self, id: &VideoId, inputs: &str, at: &str, media_ext: Option<&str>) -> Result<(), StoreError> {
        if let Some(ext) = media_ext {
            self.db.execute("UPDATE videos SET media_ext = ?2 WHERE id = ?1", params![id.as_str(), ext])?;
        }
        self.db.execute(
            "INSERT INTO file_conform (video_id, inputs, done_at, error, failures, retry_after) VALUES (?1, ?2, ?3, NULL, 0, NULL)
             ON CONFLICT(video_id) DO UPDATE SET inputs = excluded.inputs, done_at = excluded.done_at, error = NULL,
                 failures = 0, retry_after = NULL",
            params![id.as_str(), inputs, at],
        )?;
        Ok(())
    }

    /// The rewrite failed: say why, and when to try again. Returns how many times it has failed in a row.
    pub fn conform_failed(&self, id: &VideoId, error: &str, retry_after: &str) -> Result<i64, StoreError> {
        self.db.execute(
            "INSERT INTO file_conform (video_id, error, failures, retry_after) VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(video_id) DO UPDATE SET error = excluded.error, failures = failures + 1,
                 retry_after = excluded.retry_after",
            params![id.as_str(), error, retry_after],
        )?;
        Ok(self.db.query_row("SELECT failures FROM file_conform WHERE video_id = ?1", [id.as_str()], |r| r.get(0))?)
    }
}

#[cfg(test)]
mod tests {
    use crate::Store;
    use crate::tests::entry;
    use tubekeep_core::VideoId;

    #[test]
    fn done_and_failed_are_remembered_and_a_new_extension_reaches_the_index() {
        let s = Store::open_in_memory().expect("store");
        s.upsert(&entry("aaaaaaaaaaa", "UCaaaaaaaaaaaaaaaaaaaaaa", "A")).expect("upsert");
        let id: VideoId = "aaaaaaaaaaa".parse().expect("id");
        let src = s.conform_sources().expect("sources");
        assert_eq!(src.len(), 1);
        assert_eq!(src[0].segments_json, None);
        assert_eq!(s.conform_failed(&id, "ffmpeg: no", "2026-12-20T00:00:00Z").expect("failed"), 1);
        assert_eq!(s.conform_failed(&id, "ffmpeg: no", "2026-12-21T00:00:00Z").expect("failed"), 2);
        let row = &s.conform_rows().expect("rows")["aaaaaaaaaaa"];
        assert_eq!((row.failures, row.error.as_deref(), row.inputs.as_deref()), (2, Some("ffmpeg: no"), None));
        s.conform_done(&id, "k1", "2026-12-19T00:00:00Z", Some("mp4")).expect("done");
        let row = &s.conform_rows().expect("rows")["aaaaaaaaaaa"];
        assert_eq!((row.failures, row.error.as_deref(), row.inputs.as_deref()), (0, None, Some("k1")));
        assert_eq!(s.conform_sources().expect("sources")[0].media_ext, "mp4");
    }
}

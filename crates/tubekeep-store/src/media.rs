//! What each media file holds, as ffprobe read it (schema step 18): kept so the File panel needs no ffprobe.

use crate::{Store, StoreError};
use rusqlite::{OptionalExtension, params};
use tubekeep_core::VideoId;

/// A stored reading: which file it is of (`rel`, `size_bytes`) and the reading itself (JSON).
#[derive(Debug, Clone, PartialEq)]
pub struct MediaInfoRow {
    pub rel: String,
    pub size_bytes: u64,
    pub info: String,
}

/// The main fields of a reading, for the columns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaSummary {
    pub container: String,
    pub vcodec: Option<String>,
    pub height: Option<u32>,
    pub acodec: Option<String>,
}

impl Store {
    pub fn media_info(&self, id: &VideoId) -> Result<Option<MediaInfoRow>, StoreError> {
        Ok(self
            .db
            .query_row("SELECT rel, size_bytes, info FROM media_info WHERE video_id = ?1", [id.as_str()], |r| {
                Ok(MediaInfoRow { rel: r.get(0)?, size_bytes: r.get::<_, i64>(1)?.max(0) as u64, info: r.get(2)? })
            })
            .optional()?)
    }

    pub fn media_info_put(&self, id: &VideoId, row: &MediaInfoRow, sum: &MediaSummary, at: &str) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO media_info (video_id, rel, size_bytes, container, vcodec, height, acodec, info, read_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(video_id) DO UPDATE SET rel = ?2, size_bytes = ?3, container = ?4, vcodec = ?5, height = ?6,
               acodec = ?7, info = ?8, read_at = ?9",
            params![
                id.as_str(),
                row.rel,
                i64::try_from(row.size_bytes).unwrap_or(i64::MAX),
                sum.container,
                sum.vcodec,
                sum.height,
                sum.acodec,
                row.info,
                at
            ],
        )?;
        Ok(())
    }

    /// The video's media file now has extension `ext` (found on the disk under the same name).
    pub fn set_media_ext(&self, id: &VideoId, ext: &str) -> Result<(), StoreError> {
        self.db.execute("UPDATE videos SET media_ext = ?2 WHERE id = ?1", rusqlite::params![id.as_str(), ext])?;
        Ok(())
    }

    /// Videos with a media file and no reading of it yet (or one of another file), with the file's path.
    pub fn media_info_missing(&self) -> Result<Vec<(String, String)>, StoreError> {
        let mut st = self.db.prepare(
            "SELECT v.id, c.dir || '/' || v.stem || '.' || v.media_ext FROM videos v JOIN channels c ON c.id = v.channel_id
             LEFT JOIN media_info m ON m.video_id = v.id
             WHERE v.media_ext IS NOT NULL AND (m.video_id IS NULL OR m.rel <> c.dir || '/' || v.stem || '.' || v.media_ext)
             ORDER BY v.added_at DESC",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::{MediaInfoRow, MediaSummary};
    use crate::Store;
    use crate::tests::entry;
    use tubekeep_core::VideoId;

    #[test]
    fn a_reading_is_kept_until_the_file_is_another() {
        let s = Store::open_in_memory().expect("store");
        let e = entry("aaaaaaaaaaa", "A", "20261201");
        s.upsert(&e).expect("upsert");
        let rel = e.media_rel_path().expect("rel");
        assert_eq!(s.media_info_missing().expect("missing"), vec![("aaaaaaaaaaa".to_owned(), rel.clone())]);
        let id: VideoId = "aaaaaaaaaaa".parse().expect("id");
        let row = MediaInfoRow { rel: rel.clone(), size_bytes: 10, info: "{}".into() };
        let sum = MediaSummary { container: "mkv".into(), vcodec: Some("av1".into()), height: Some(1080), acodec: Some("opus".into()) };
        s.media_info_put(&id, &row, &sum, "2026-12-20T00:00:00Z").expect("put");
        assert!(s.media_info_missing().expect("missing").is_empty());
        assert_eq!(s.media_info(&id).expect("get"), Some(row));
        // The files job turned it into another file: it is missing again until read.
        let mut e2 = e.clone();
        e2.media_ext = Some("webm".into());
        s.upsert(&e2).expect("upsert");
        assert_eq!(s.media_info_missing().expect("missing").len(), 1);
    }
}

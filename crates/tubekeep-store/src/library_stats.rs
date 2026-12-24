//! The library in numbers (the Statistics page): sizes, hours, codecs, resolutions, subtitle and comment coverage.
//! Sizes and codecs come from the file details the upkeep pass reads (`media_info`); `files_read` says how many
//! videos that covers, so a page shown before the pass finished says so instead of showing too little.

use crate::{Store, StoreError};
use serde::Serialize;

/// One row of a breakdown: a key (a codec, `1080p`, a year…), its videos, their size and length.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Share {
    pub key: String,
    pub videos: u64,
    pub bytes: u64,
    pub seconds: u64,
}

/// One subtitle language: videos with a track written by people, and with an automatic one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LangShare {
    pub lang: String,
    pub manual: u64,
    pub auto: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelShare {
    pub id: String,
    pub name: String,
    pub videos: u64,
    pub bytes: u64,
    pub seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct LibraryStats {
    pub videos: u64,
    pub seconds: u64,
    /// Of the files whose details are read.
    pub bytes: u64,
    /// Videos whose file details are read (sizes and codecs cover these).
    pub files_read: u64,
    /// Videos without a media file (metadata only).
    pub without_file: u64,
    pub video_codecs: Vec<Share>,
    pub audio_codecs: Vec<Share>,
    pub resolutions: Vec<Share>,
    pub containers: Vec<Share>,
    /// By upload year, newest first.
    pub years: Vec<Share>,
    /// The biggest channels by size, at most [`TOP_CHANNELS`].
    pub channels: Vec<ChannelShare>,
    /// Videos with at least one subtitle track, and with one written by people.
    pub with_subtitles: u64,
    pub with_manual_subtitles: u64,
    pub subtitle_tracks: u64,
    pub languages: Vec<LangShare>,
    pub with_comments: u64,
    pub with_live_chat: u64,
}

pub const TOP_CHANNELS: usize = 15;

/// The two tables, read from the indexes that hold just the columns used here: the rows themselves carry the
/// descriptions and ffprobe's answers, and this page read all of them six times over.
const VIDEOS: &str = "videos v INDEXED BY videos_facts";
const FILES: &str = "media_info m INDEXED BY media_info_facts";

/// A resolution bucket from the video stream's height (what YouTube calls it).
const RESOLUTION: &str = "CASE WHEN m.height IS NULL THEN 'audio only'
    WHEN m.height >= 2000 THEN '2160p' WHEN m.height >= 1300 THEN '1440p' WHEN m.height >= 1000 THEN '1080p'
    WHEN m.height >= 700 THEN '720p' WHEN m.height >= 460 THEN '480p' ELSE 'lower' END";

impl Store {
    pub fn library_stats(&self) -> Result<LibraryStats, StoreError> {
        let n = |v: i64| u64::try_from(v).unwrap_or(0);
        let mut s = LibraryStats::default();
        (s.videos, s.seconds, s.without_file, s.with_comments, s.with_live_chat) = self.db.query_row(
            "SELECT count(*), coalesce(sum(duration_s), 0), sum(media_ext IS NULL), sum(has_comments), sum(has_live_chat) FROM videos",
            [],
            |r| {
                Ok((
                    n(r.get(0)?),
                    n(r.get(1)?),
                    n(r.get::<_, Option<i64>>(2)?.unwrap_or(0)),
                    n(r.get::<_, Option<i64>>(3)?.unwrap_or(0)),
                    n(r.get::<_, Option<i64>>(4)?.unwrap_or(0)),
                ))
            },
        )?;
        (s.files_read, s.bytes) = self.db.query_row(
            "SELECT count(*), coalesce(sum(m.size_bytes), 0) FROM media_info m JOIN videos v ON v.id = m.video_id",
            [],
            |r| Ok((n(r.get(0)?), n(r.get(1)?))),
        )?;
        let by = |key: &str| self.shares(key);
        s.video_codecs = by("coalesce(m.vcodec, 'none')")?;
        s.audio_codecs = by("coalesce(m.acodec, 'none')")?;
        s.resolutions = by(RESOLUTION)?;
        s.containers = by("m.container")?;
        s.years = self.shares_all("coalesce(substr(v.upload_date, 1, 4), 'unknown')")?;
        s.years.sort_by(|a, b| b.key.cmp(&a.key));
        s.channels = {
            let mut st = self.db.prepare(&format!(
                "SELECT c.id, c.name, count(*), coalesce(sum(m.size_bytes), 0), coalesce(sum(v.duration_s), 0)
                 FROM {VIDEOS} JOIN channels c ON c.id = v.channel_id LEFT JOIN {FILES} ON m.video_id = v.id
                 GROUP BY c.id ORDER BY 4 DESC, 3 DESC LIMIT {TOP_CHANNELS}"
            ))?;
            st.query_map([], |r| {
                Ok(ChannelShare { id: r.get(0)?, name: r.get(1)?, videos: n(r.get(2)?), bytes: n(r.get(3)?), seconds: n(r.get(4)?) })
            })?
            .collect::<Result<_, _>>()?
        };
        (s.with_subtitles, s.with_manual_subtitles, s.subtitle_tracks) = self.db.query_row(
            "SELECT count(DISTINCT s.video_id), count(DISTINCT CASE WHEN s.auto = 0 THEN s.video_id END), count(*)
             FROM subtitles s JOIN videos v ON v.id = s.video_id",
            [],
            |r| Ok((n(r.get(0)?), n(r.get(1)?), n(r.get(2)?))),
        )?;
        s.languages = {
            let mut st = self.db.prepare(
                "SELECT s.lang, sum(s.auto = 0), sum(s.auto = 1) FROM subtitles s JOIN videos v ON v.id = s.video_id
                 GROUP BY s.lang ORDER BY count(*) DESC, s.lang",
            )?;
            st.query_map([], |r| Ok(LangShare { lang: r.get(0)?, manual: n(r.get(1)?), auto: n(r.get(2)?) }))?.collect::<Result<_, _>>()?
        };
        Ok(s)
    }

    /// The videos whose file details are read, broken down by `key` (an SQL expression over `m` and `v`), biggest first.
    fn shares(&self, key: &str) -> Result<Vec<Share>, StoreError> {
        self.share_query(&format!(
            "SELECT {key}, count(*), sum(m.size_bytes), coalesce(sum(v.duration_s), 0)
             FROM {FILES} JOIN {VIDEOS} ON v.id = m.video_id GROUP BY 1 ORDER BY 3 DESC, 2 DESC"
        ))
    }

    /// Every video broken down by `key`, sizes where they are read.
    fn shares_all(&self, key: &str) -> Result<Vec<Share>, StoreError> {
        self.share_query(&format!(
            "SELECT {key}, count(*), coalesce(sum(m.size_bytes), 0), coalesce(sum(v.duration_s), 0)
             FROM {VIDEOS} LEFT JOIN {FILES} ON m.video_id = v.id GROUP BY 1"
        ))
    }

    fn share_query(&self, sql: &str) -> Result<Vec<Share>, StoreError> {
        let n = |v: i64| u64::try_from(v).unwrap_or(0);
        let mut st = self.db.prepare(sql)?;
        let rows = st.query_map([], |r| Ok(Share { key: r.get(0)?, videos: n(r.get(1)?), bytes: n(r.get(2)?), seconds: n(r.get(3)?) }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::entry;
    use crate::{MediaInfoRow, MediaSummary, Store};
    use tubekeep_core::VideoId;

    #[test]
    fn the_library_in_numbers() {
        let s = Store::open_in_memory().expect("store");
        for (id, date) in [("aaaaaaaaaaa", "20261201"), ("bbbbbbbbbbb", "20251101"), ("ccccccccccc", "20251102")] {
            s.upsert(&entry(id, "A", date)).expect("upsert");
        }
        let put = |id: &str, size: u64, codec: &str, height: u32| {
            let id: VideoId = id.parse().expect("id");
            let row = MediaInfoRow { rel: "x".into(), size_bytes: size, info: "{}".into() };
            let sum =
                MediaSummary { container: "mkv".into(), vcodec: Some(codec.into()), height: Some(height), acodec: Some("opus".into()) };
            s.media_info_put(&id, &row, &sum, "2026-12-20T00:00:00Z").expect("put");
        };
        put("aaaaaaaaaaa", 3_000, "av1", 1440);
        put("bbbbbbbbbbb", 1_000, "vp9", 1080);
        let st = s.library_stats().expect("stats");
        assert_eq!((st.videos, st.files_read, st.bytes), (3, 2, 4_000), "one file not read yet");
        assert_eq!(st.video_codecs.iter().map(|c| (c.key.as_str(), c.bytes)).collect::<Vec<_>>(), [("av1", 3_000), ("vp9", 1_000)]);
        assert_eq!(st.resolutions.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["1440p", "1080p"]);
        assert_eq!(st.years.iter().map(|y| (y.key.as_str(), y.videos)).collect::<Vec<_>>(), [("2026", 1), ("2025", 2)]);
        assert_eq!((st.channels.len(), st.channels[0].videos, st.channels[0].bytes), (1, 3, 4_000));
    }
}

/// A kept file bigger than it needs to be (Statistics → Big files).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BigFile {
    pub id: String,
    pub title: String,
    pub channel_name: String,
    pub bytes: u64,
    /// The video stream's smaller side (yt-dlp's `res`: a portrait 1080×1920 video is 1080).
    pub res: u32,
    pub seconds: u64,
    /// Already queued for a replacement.
    pub queued: bool,
}

impl Store {
    /// Kept files whose smaller side is above `res`, bigger than `min_bytes` and at least `min_seconds` long,
    /// biggest first (from the file details; files not read yet are not among them). Videos gone from YouTube are
    /// left out: they cannot be downloaded again, and their file is the only copy. So are the user's own videos.
    pub fn big_files(&self, res: u32, min_bytes: u64, min_seconds: u64) -> Result<Vec<BigFile>, StoreError> {
        let gone = crate::browse::gone_list();
        let mut st = self.db.prepare(&format!(
            "SELECT v.id, v.title, c.name, m.size_bytes,
                    min(json_extract(m.info, '$.video[0].width'), json_extract(m.info, '$.video[0].height')) AS side,
                    coalesce(v.duration_s, 0), q.replace_height IS NOT NULL
             FROM media_info m JOIN videos v ON v.id = m.video_id JOIN channels c ON c.id = v.channel_id
             LEFT JOIN queue q ON q.video_id = v.id
             WHERE side > ?1 AND m.size_bytes > ?2 AND coalesce(v.duration_s, 0) >= ?3 AND v.availability NOT IN ({gone})
             ORDER BY m.size_bytes DESC"
        ))?;
        let n = |v: i64| u64::try_from(v).unwrap_or(0);
        let rows = st.query_map(
            rusqlite::params![res, i64::try_from(min_bytes).unwrap_or(i64::MAX), i64::try_from(min_seconds).unwrap_or(i64::MAX)],
            |r| {
                Ok(BigFile {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    channel_name: r.get(2)?,
                    bytes: n(r.get(3)?),
                    res: u32::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                    seconds: n(r.get(5)?),
                    queued: r.get(6)?,
                })
            },
        )?;
        let mut files = rows.collect::<Result<Vec<_>, _>>()?;
        files.retain(|f| f.id.parse::<tubekeep_core::YtVideoId>().is_ok());
        Ok(files)
    }
}

#[cfg(test)]
mod big_tests {
    use crate::tests::entry;
    use crate::{MediaInfoRow, MediaSummary, Store};
    use tubekeep_core::VideoId;

    #[test]
    fn big_files_go_by_the_smaller_side_size_and_length() {
        let s = Store::open_in_memory().expect("store");
        let put = |id: &str, size: u64, w: u32, h: u32| {
            s.upsert(&entry(id, "A", "20261201")).expect("upsert");
            let vid: VideoId = id.parse().expect("id");
            let info = format!(r#"{{"video":[{{"codec":"av1","width":{w},"height":{h}}}]}}"#);
            let row = MediaInfoRow { rel: "x".into(), size_bytes: size, info };
            let sum = MediaSummary { container: "mkv".into(), vcodec: Some("av1".into()), height: Some(h), acodec: None };
            s.media_info_put(&vid, &row, &sum, "2026-12-20T00:00:00Z").expect("put");
        };
        put("aaaaaaaaaaa", 3 << 30, 2560, 1440);
        put("bbbbbbbbbbb", 3 << 30, 1080, 1920); // portrait 1080p: not above 1080
        put("ccccccccccc", 1 << 30, 2560, 1440); // too small
        put("ddddddddddd", 3 << 30, 2560, 1440); // gone from YouTube: its file is the only copy
        s.db.execute("UPDATE videos SET availability = 'deleted' WHERE id = 'ddddddddddd'", []).expect("gone");
        let big = s.big_files(1080, 2 << 30, 0).expect("big");
        assert_eq!(big.iter().map(|b| (b.id.as_str(), b.res)).collect::<Vec<_>>(), [("aaaaaaaaaaa", 1440)]);
    }
}

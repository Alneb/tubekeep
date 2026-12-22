//! What the server reads: filtered, paged video lists, one video in full, channels, counts.

use crate::{ROW_COLUMNS, ROW_SELECT, Store, StoreError, VideoRow};
use rusqlite::types::Value as Sql;
use rusqlite::{OptionalExtension, params_from_iter};
use tubekeep_core::query::Query;
use tubekeep_core::{Availability, ChannelId, VideoId, VideoKind};
use tubekeep_files::names::THUMB_SUFFIX;

/// One page of a longer list; `total` counts every match, not just this page.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
}

/// Which videos a list shows. Every field narrows; the default is the whole library, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VideoFilter {
    /// Full-text words (title, description, channel, tags); all must match, best match first.
    pub terms: Vec<String>,
    /// Words that must each appear in the channel's name.
    pub channel_words: Vec<String>,
    pub channel_id: Option<ChannelId>,
    pub kind: Option<VideoKind>,
    /// `Some(true)`: only videos YouTube still serves; `Some(false)`: only gone ones.
    pub served: Option<bool>,
    /// `(user, true)`: only what that user watched; `(user, false)`: only what they did not.
    pub watched: Option<(String, bool)>,
    /// The order when there are no full-text words (those sort by relevance).
    pub sort: Sort,
}

/// How a video list is ordered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    /// Upload date, newest first.
    #[default]
    Newest,
    Oldest,
    /// When it came into the archive, latest first.
    Added,
    Title,
    Longest,
    Shortest,
}

impl Sort {
    pub fn parse(s: &str) -> Option<Sort> {
        Some(match s {
            "newest" => Sort::Newest,
            "oldest" => Sort::Oldest,
            "added" => Sort::Added,
            "title" => Sort::Title,
            "longest" => Sort::Longest,
            "shortest" => Sort::Shortest,
            _ => return None,
        })
    }

    fn sql(self) -> &'static str {
        match self {
            Sort::Newest => "v.upload_date DESC, v.id",
            Sort::Oldest => "v.upload_date IS NULL, v.upload_date, v.id",
            Sort::Added => "v.added_at DESC, v.id",
            Sort::Title => "v.title COLLATE NOCASE, v.id",
            Sort::Longest => "v.duration_s DESC, v.id",
            Sort::Shortest => "v.duration_s IS NULL, v.duration_s, v.id",
        }
    }
}

impl VideoFilter {
    pub fn from_query(q: &Query) -> VideoFilter {
        VideoFilter { terms: q.terms.clone(), channel_words: q.channel.clone(), served: q.active, ..VideoFilter::default() }
    }
}

/// Everything the watch page needs about a video that the list row does not carry.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoDetail {
    pub row: VideoRow,
    pub description: String,
    pub tags: Vec<String>,
    pub language: Option<String>,
    pub channel_handle: Option<String>,
    /// `(lang, auto)` of every subtitle kept.
    pub subtitles: Vec<(String, bool)>,
    pub has_comments: bool,
    pub has_live_chat: bool,
    pub added_at: String,
    /// When the availability last changed (from the history), if it ever did.
    pub availability_since: Option<String>,
    /// Folder and stem: where the sidecars are.
    pub channel_dir: String,
    pub stem: String,
}

impl VideoDetail {
    /// The players' thumbnail, relative to the library root.
    pub fn thumb_rel(&self) -> String {
        format!("{}/{}{THUMB_SUFFIX}", self.channel_dir, self.stem)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRow {
    pub id: ChannelId,
    pub name: String,
    pub handle: Option<String>,
    pub videos: usize,
    /// Newest upload date among its videos (`YYYY-MM-DD`).
    pub latest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub videos: usize,
    pub channels: usize,
    pub shorts: usize,
    pub live: usize,
    pub gone: usize,
    pub seconds: u64,
    pub queue_pending: usize,
    pub queue_failed: usize,
}

/// How well a video matches, lower is better: a word in the title counts most, then the channel's name, the tags and
/// the description (in the order of `video_fts`' columns; the first is unused).
const RANK: &str = "bm25(video_fts, 0.0, 8.0, 1.0, 4.0, 3.0)";

/// The FTS5 query for `terms`: each word quoted (operators in user input are neutralised), all must match.
/// Every term must be there, each also as the start of a longer word (`elephant` finds "elephants").
pub(crate) fn fts_match(terms: &[String]) -> Option<String> {
    let quoted: Vec<String> = terms.iter().map(|t| format!("\"{}\"*", t.replace('"', "\"\""))).collect();
    (!quoted.is_empty()).then(|| quoted.join(" "))
}

/// What the search box offers while typing: channels whose name has every word, and videos whose
/// title has every word, the last one as a prefix (`lin` finds Linux).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Suggestions {
    /// `(channel id, name)`, the channels with most videos first.
    pub channels: Vec<(String, String)>,
    /// `(video id, title)`, best title match first.
    pub videos: Vec<(String, String)>,
}

impl Store {
    /// At most `channels` channels and `videos` videos for what is typed so far.
    pub fn suggest(&self, text: &str, channels: usize, videos: usize) -> Result<Suggestions, StoreError> {
        let words: Vec<&str> = text.split_whitespace().take(8).collect();
        let Some((last, rest)) = words.split_last() else { return Ok(Suggestions::default()) };
        let lim = |n: usize| i64::try_from(n).unwrap_or(10);
        let likes: Vec<String> = words.iter().map(|w| like_anywhere(w)).collect();
        let wheres = (1..=likes.len()).map(|i| format!("c.name LIKE ?{i} ESCAPE '\\'")).collect::<Vec<_>>().join(" AND ");
        let mut args: Vec<Sql> = likes.into_iter().map(Sql::Text).collect();
        args.push(Sql::Integer(lim(channels)));
        let mut st = self.db.prepare_cached(&format!(
            "SELECT c.id, c.name FROM channels c WHERE {wheres}
             ORDER BY (SELECT count(*) FROM videos v WHERE v.channel_id = c.id) DESC, c.name LIMIT ?{}",
            args.len()
        ))?;
        let channels = st.query_map(params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let quote = |w: &str| format!("\"{}\"", w.replace('"', "\"\""));
        let mut phrase: Vec<String> = rest.iter().map(|w| quote(w)).collect();
        phrase.push(format!("{}*", quote(last)));
        // The best matches first, by the word index alone; only those few rows are then read.
        let mut st = self.db.prepare_cached(&format!(
            "WITH h AS MATERIALIZED (SELECT rowid AS n, {RANK} AS k FROM video_fts WHERE video_fts MATCH ?1 ORDER BY k, n LIMIT ?2)
             SELECT v.id, v.title FROM h JOIN video_rows r ON r.n = h.n JOIN videos v ON v.id = r.id ORDER BY h.k, h.n"
        ))?;
        let videos = st
            .query_map(rusqlite::params![format!("{{title}} : ({})", phrase.join(" ")), lim(videos)], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(Suggestions { channels, videos })
    }
}

/// A `LIKE` pattern matching `word` anywhere, with `%`, `_` and `\` taken literally (`ESCAPE '\'`).
pub(crate) fn like_anywhere(word: &str) -> String {
    let mut s = String::from("%");
    for c in word.chars() {
        if matches!(c, '%' | '_' | '\\') {
            s.push('\\');
        }
        s.push(c);
    }
    s.push('%');
    s
}

/// The SQL list of the gone availabilities, from [`Availability::is_gone`] (constants, never user input).
pub(crate) fn gone_list() -> String {
    Availability::ALL.into_iter().filter(|a| a.is_gone()).map(|a| format!("'{}'", a.as_str())).collect::<Vec<_>>().join(",")
}

fn count(n: i64) -> usize {
    usize::try_from(n).unwrap_or(0)
}

impl Store {
    /// Videos matching `f`, `limit` of them from `offset`.
    pub fn find_videos(&self, f: &VideoFilter, offset: usize, limit: usize) -> Result<Page<VideoRow>, StoreError> {
        let mut wheres: Vec<String> = Vec::new();
        let mut args: Vec<Sql> = Vec::new();
        let fts = fts_match(&f.terms);
        if let Some(m) = &fts {
            args.push(Sql::Text(m.clone()));
        }
        for w in &f.channel_words {
            args.push(Sql::Text(like_anywhere(w)));
            wheres.push(format!("c.name LIKE ?{} ESCAPE '\\'", args.len()));
        }
        if let Some(id) = &f.channel_id {
            args.push(Sql::Text(id.as_str().to_owned()));
            wheres.push(format!("v.channel_id = ?{}", args.len()));
        }
        if let Some(k) = f.kind {
            args.push(Sql::Text(k.as_str().to_owned()));
            wheres.push(format!("v.kind = ?{}", args.len()));
        }
        if let Some(served) = f.served {
            wheres.push(format!("v.availability {} ({})", if served { "NOT IN" } else { "IN" }, gone_list()));
        }
        if let Some((user, watched)) = &f.watched {
            args.push(Sql::Text(user.clone()));
            wheres.push(format!(
                "{} EXISTS (SELECT 1 FROM user_video u WHERE u.user = ?{} AND u.video_id = v.id AND u.watched_at IS NOT NULL)",
                if *watched { "" } else { "NOT" },
                args.len()
            ));
        }
        let filter = if wheres.is_empty() { String::new() } else { format!(" WHERE {}", wheres.join(" AND ")) };
        // With words, the matches come from the word index alone (`h`: which row, how well), never from the stored
        // text: reading each match's description to learn its id made a search cost as much as reading the library.
        let hits = |k: &str| format!("h AS MATERIALIZED (SELECT rowid AS n{k} FROM video_fts WHERE video_fts MATCH ?1)");
        const VIA: &str = "h JOIN video_rows r ON r.n = h.n JOIN videos v ON v.id = r.id JOIN channels c ON c.id = v.channel_id";
        let total: i64 = self.db.query_row(
            &match (&fts, wheres.is_empty()) {
                (None, _) => format!("SELECT count(*) FROM videos v JOIN channels c ON c.id = v.channel_id{filter}"),
                (Some(_), true) => "SELECT count(*) FROM video_fts WHERE video_fts MATCH ?1".to_owned(),
                (Some(_), false) => format!("WITH {} SELECT count(*) FROM {VIA}{filter}", hits("")),
            },
            params_from_iter(args.iter()),
            |r| r.get(0),
        )?;
        args.push(Sql::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        args.push(Sql::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));
        let page = format!("LIMIT ?{} OFFSET ?{}", args.len() - 1, args.len());
        let sql = match (&fts, wheres.is_empty()) {
            (None, _) => format!("{ROW_SELECT}{filter} ORDER BY {} {page}", f.sort.sql()),
            // Nothing else narrows the list: the page is cut before any video is read.
            (Some(_), true) => format!(
                "WITH h AS MATERIALIZED (SELECT rowid AS n, {RANK} AS k FROM video_fts WHERE video_fts MATCH ?1 ORDER BY k, n {page})
                 {ROW_COLUMNS} FROM {VIA} ORDER BY h.k, h.n"
            ),
            (Some(_), false) => {
                format!("WITH {} {ROW_COLUMNS} FROM {VIA}{filter} ORDER BY h.k, h.n {page}", hits(&format!(", {RANK} AS k")))
            }
        };
        let items = self.rows(&sql, params_from_iter(args.iter()))?;
        Ok(Page { items, total: count(total) })
    }

    pub fn video(&self, id: &VideoId) -> Result<Option<VideoDetail>, StoreError> {
        let Some(row) = self.rows(&format!("{ROW_SELECT} WHERE v.id = ?1"), [id.as_str()])?.pop() else {
            return Ok(None);
        };
        let extra = self
            .db
            .query_row(
                "SELECT v.description, v.tags, v.language, c.handle, v.has_comments, v.has_live_chat, v.added_at,
                        v.availability_since, c.dir, v.stem
                 FROM videos v JOIN channels c ON c.id = v.channel_id WHERE v.id = ?1",
                [id.as_str()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, bool>(4)?,
                        r.get::<_, bool>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            description,
            tags,
            language,
            channel_handle,
            has_comments,
            has_live_chat,
            added_at,
            availability_since,
            channel_dir,
            stem,
        )) = extra
        else {
            return Ok(None);
        };
        let tags = serde_json::from_str(&tags).map_err(|_| StoreError::Corrupt { column: "videos.tags", value: tags })?;
        let mut st = self.db.prepare("SELECT lang, auto FROM subtitles WHERE video_id = ?1 ORDER BY lang, auto")?;
        let subtitles = st.query_map([id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(Some(VideoDetail {
            row,
            description,
            tags,
            language,
            channel_handle,
            subtitles,
            has_comments,
            has_live_chat,
            added_at,
            availability_since,
            channel_dir,
            stem,
        }))
    }

    /// Channels whose name contains every word of `words` (all when empty), by name.
    pub fn find_channels(&self, words: &[String], offset: usize, limit: usize) -> Result<Page<ChannelRow>, StoreError> {
        let mut args: Vec<Sql> = words.iter().map(|w| Sql::Text(like_anywhere(w))).collect();
        let filter = if args.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", (1..=args.len()).map(|i| format!("c.name LIKE ?{i} ESCAPE '\\'")).collect::<Vec<_>>().join(" AND "))
        };
        let total: i64 =
            self.db.query_row(&format!("SELECT count(*) FROM channels c{filter}"), params_from_iter(args.iter()), |r| r.get(0))?;
        args.push(Sql::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        args.push(Sql::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));
        let n = args.len();
        let items = self.channel_rows(
            &format!("{CHANNEL_SELECT}{filter} GROUP BY c.id ORDER BY c.name COLLATE NOCASE, c.id LIMIT ?{} OFFSET ?{n}", n - 1),
            params_from_iter(args.iter()),
        )?;
        Ok(Page { items, total: count(total) })
    }

    pub fn channel(&self, id: &ChannelId) -> Result<Option<ChannelRow>, StoreError> {
        Ok(self.channel_rows(&format!("{CHANNEL_SELECT} WHERE c.id = ?1 GROUP BY c.id"), [id.as_str()])?.pop())
    }

    fn channel_rows<P: rusqlite::Params>(&self, sql: &str, p: P) -> Result<Vec<ChannelRow>, StoreError> {
        let mut st = self.db.prepare(sql)?;
        let raw = st.query_map(p, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        raw.map(|row| {
            let (id, name, handle, videos, latest) = row?;
            Ok(ChannelRow {
                id: id.parse().map_err(|_| StoreError::Corrupt { column: "channels.id", value: id.clone() })?,
                name,
                handle,
                videos: count(videos),
                latest,
            })
        })
        .collect()
    }

    pub fn stats(&self) -> Result<Stats, StoreError> {
        let gone = gone_list();
        Ok(self.db.query_row(
            &format!(
                "SELECT (SELECT count(*) FROM videos), (SELECT count(*) FROM channels),
                    (SELECT count(*) FROM videos WHERE kind = 'short'), (SELECT count(*) FROM videos WHERE kind = 'live'),
                    (SELECT count(*) FROM videos WHERE availability IN ({gone})),
                    (SELECT coalesce(sum(duration_s), 0) FROM videos),
                    (SELECT count(*) FROM queue WHERE state IN ('pending', 'priority')), (SELECT count(*) FROM queue WHERE state = 'failed')"
            ),
            [],
            |r| {
                Ok(Stats {
                    videos: count(r.get(0)?),
                    channels: count(r.get(1)?),
                    shorts: count(r.get(2)?),
                    live: count(r.get(3)?),
                    gone: count(r.get(4)?),
                    seconds: u64::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
                    queue_pending: count(r.get(6)?),
                    queue_failed: count(r.get(7)?),
                })
            },
        )?)
    }
}

const CHANNEL_SELECT: &str =
    "SELECT c.id, c.name, c.handle, count(v.id), max(v.upload_date) FROM channels c LEFT JOIN videos v ON v.channel_id = c.id";

impl Store {
    /// The channel's folder under the library root, if the index knows the channel.
    pub fn channel_dir(&self, id: &ChannelId) -> Result<Option<String>, StoreError> {
        Ok(self.db.query_row("SELECT dir FROM channels WHERE id = ?1", [id.as_str()], |r| r.get(0)).optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::VideoFilter;
    use crate::Store;
    use crate::tests::entry;
    use tubekeep_core::query::Query;
    use tubekeep_core::{Availability, VideoKind};

    fn library() -> Store {
        let s = Store::open_in_memory().expect("open");
        s.upsert(&entry("jNQXAC9IVRw", "Me at the zoo", "20050424")).expect("upsert");
        let mut e = entry("dQw4w9WgXcQ", "Never gonna give you up", "20091025");
        e.info.availability = Availability::Deleted;
        e.info.kind = VideoKind::Short;
        s.upsert(&e).expect("upsert");
        s
    }

    fn ids(p: &crate::Page<crate::VideoRow>) -> Vec<&str> {
        p.items.iter().map(|r| r.id.as_str()).collect()
    }

    /// Words found through the word index alone: filters, counts and pages agree, an update or a delete leaves no
    /// stale words, and a title match comes before one in the description.
    #[test]
    fn words_filters_updates_and_order() {
        let s = library();
        let q = |t: &str| VideoFilter { terms: vec![t.into()], ..VideoFilter::default() };
        s.upsert(&entry("bbbbbbbbbbb", "Two giraffes", "20190101")).expect("upsert");
        let mut e = entry("aaaaaaaaaaa", "Something else", "20200101");
        e.info.description = "a giraffe is mentioned here".into();
        s.upsert(&e).expect("upsert");
        let hits = s.find_videos(&q("giraffe"), 0, 10).expect("giraffe");
        assert_eq!((ids(&hits), hits.total), (vec!["bbbbbbbbbbb", "aaaaaaaaaaa"], 2), "title first");
        let second = s.find_videos(&q("giraffe"), 1, 1).expect("page 2");
        assert_eq!((ids(&second), second.total), (vec!["aaaaaaaaaaa"], 2));
        let gone = s.find_videos(&VideoFilter { served: Some(false), ..q("give") }, 0, 10).expect("gone");
        assert_eq!((ids(&gone), gone.total), (vec!["dQw4w9WgXcQ"], 1));
        assert_eq!(s.find_videos(&VideoFilter { served: Some(true), ..q("give") }, 0, 10).expect("served").total, 0);
        e.info.description = "nothing".into();
        s.upsert(&e).expect("again");
        assert_eq!(s.find_videos(&q("giraffe"), 0, 10).expect("updated").total, 1);
        s.video_delete(&"bbbbbbbbbbb".parse().expect("id"), None).expect("delete");
        assert_eq!(s.find_videos(&q("giraffe"), 0, 10).expect("deleted").total, 0);
        assert!(s.suggest("giraffe", 5, 5).expect("suggest").videos.is_empty());
    }

    #[test]
    fn filters_pages_and_counts() {
        let s = library();
        let all = s.find_videos(&VideoFilter::default(), 0, 10).expect("all");
        assert_eq!((ids(&all), all.total), (vec!["dQw4w9WgXcQ", "jNQXAC9IVRw"], 2), "newest first");
        let page = s.find_videos(&VideoFilter::default(), 1, 1).expect("page 2");
        assert_eq!((ids(&page), page.total), (vec!["jNQXAC9IVRw"], 2), "total counts beyond the page");

        let gone = s.find_videos(&VideoFilter::from_query(&Query::parse("video: active:no")), 0, 10).expect("gone");
        assert_eq!(ids(&gone), vec!["dQw4w9WgXcQ"]);
        let q = VideoFilter::from_query(&Query::parse("video: gonna channel:JAW"));
        assert_eq!(ids(&s.find_videos(&q, 0, 10).expect("gonna")), vec!["dQw4w9WgXcQ"], "channel words match case-insensitively");
        let q = VideoFilter { channel_words: vec!["%".into()], ..VideoFilter::default() };
        assert_eq!(s.find_videos(&q, 0, 10).expect("pct").total, 0, "LIKE wildcards in input are literal");
        let q = VideoFilter { kind: Some(VideoKind::Short), ..VideoFilter::default() };
        assert_eq!(ids(&s.find_videos(&q, 0, 10).expect("shorts")), vec!["dQw4w9WgXcQ"]);
    }

    #[test]
    fn detail_channels_stats() {
        let s = library();
        let id = "jNQXAC9IVRw".parse().expect("id");
        let d = s.video(&id).expect("video").expect("present");
        assert_eq!((d.tags.clone(), d.subtitles.clone()), (vec!["zoo".to_owned(), "elephants".into()], vec![("en".to_owned(), false)]));
        assert_eq!(d.thumb_rel(), "jawed [UC4QobU6STFB0P71PMvOGN5A]/Me at the zoo [jNQXAC9IVRw]-thumb.jpg");
        assert!(s.video(&"aaaaaaaaaaa".parse().expect("id")).expect("query").is_none());

        let ch = s.find_channels(&["JAW".into()], 0, 10).expect("channels");
        assert_eq!((ch.total, ch.items[0].videos, ch.items[0].latest.as_deref()), (1, 2, Some("2009-10-25")));
        assert_eq!(s.find_channels(&["nobody".into()], 0, 10).expect("none").total, 0);
        assert_eq!(s.channel(&ch.items[0].id).expect("one"), Some(ch.items[0].clone()));

        let st = s.stats().expect("stats");
        assert_eq!((st.videos, st.channels, st.shorts, st.gone, st.seconds), (2, 1, 1, 1, 38));
    }
}

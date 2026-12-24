//! What the refresh schedule needs from the index: every video's dates, its last check, and an
//! unconfirmed "gone" verdict. The schedule itself (which videos are due) is decided in `tubekeep-jobs`.

use crate::{Store, StoreError};
use rusqlite::{OptionalExtension, params};
use tubekeep_core::{Availability, VideoId, YtVideoId};
use tubekeep_files::HistoryLine;

/// A first "gone" answer from YouTube, waiting for the second look that confirms it (a throttled or
/// flaky answer must never mark a healthy video as gone).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suspect {
    pub availability: Availability,
    /// Unix seconds of the first answer.
    pub since: i64,
}

/// One video as the schedule sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshCandidate {
    pub id: YtVideoId,
    /// `YYYY-MM-DD`, when known.
    pub upload_date: Option<String>,
    /// RFC 3339: the download, which counts as the first check.
    pub added_at: String,
    /// Unix seconds of the last refresh; `None` = never since the download.
    pub checked_at: Option<i64>,
    pub suspect: Option<Suspect>,
    /// What the index believes now: a gone video is looked at more often, to catch a mistaken verdict.
    pub availability: Availability,
    /// Unix seconds since the video lacks subtitle tracks or comments the settings want (`wanted_missing`).
    pub missing_since: Option<i64>,
    /// The gap waits in the slow lane ([`crate::Lane::Slow`]).
    pub missing_slow: bool,
    /// Unix seconds: someone asked for it to be looked at again (`refresh_asked`).
    pub asked_at: Option<i64>,
}

impl Store {
    /// `(channel folder, stem)` of a video in the index: where its files are.
    pub fn location(&self, id: &VideoId) -> Result<Option<(String, String)>, StoreError> {
        Ok(self
            .db
            .query_row("SELECT c.dir, v.stem FROM videos v JOIN channels c ON c.id = v.channel_id WHERE v.id = ?1", [id.as_str()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    /// Where every picture comes from, for making the grids' small copies ahead of time: `(video id, channel
    /// folder, stem)` of every video, newest first, and `(channel id, folder)` of every channel.
    #[allow(clippy::type_complexity)]
    pub fn picture_sources(&self) -> Result<(Vec<(String, String, String)>, Vec<(String, String)>), StoreError> {
        let mut st = self.db.prepare(
            "SELECT v.id, c.dir, v.stem FROM videos v JOIN channels c ON c.id = v.channel_id
             ORDER BY v.added_at DESC, v.id",
        )?;
        let videos = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        let mut st = self.db.prepare("SELECT id, dir FROM channels ORDER BY id")?;
        let channels = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok((videos, channels))
    }

    /// Every video YouTube knows in the index, with what the schedule needs, in id order. The user's own videos have
    /// nobody to be asked about, so they are not here.
    pub fn refresh_candidates(&self) -> Result<Vec<RefreshCandidate>, StoreError> {
        let mut st = self.db.prepare(
            "SELECT v.id, v.upload_date, v.added_at, r.checked_at, r.suspect, r.suspect_since, v.availability, m.since, a.at, coalesce(m.slow, 0)
             FROM videos v LEFT JOIN refresh r ON r.video_id = v.id LEFT JOIN wanted_missing m ON m.video_id = v.id
               LEFT JOIN refresh_asked a ON a.video_id = v.id
             ORDER BY v.id",
        )?;
        let raw = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<i64>>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<i64>>(7)?,
                r.get::<_, Option<i64>>(8)?,
                r.get::<_, bool>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in raw {
            let (id, upload_date, added_at, checked_at, suspect, since, availability, missing_since, asked_at, missing_slow) = row?;
            let id: VideoId = id.parse().map_err(|_| StoreError::Corrupt { column: "videos.id", value: id })?;
            let Some(id) = id.youtube() else { continue };
            let availability =
                Availability::parse(&availability).ok_or(StoreError::Corrupt { column: "videos.availability", value: availability })?;
            let suspect = match (suspect, since) {
                (Some(a), Some(since)) => Some(Suspect {
                    availability: Availability::parse(&a).ok_or(StoreError::Corrupt { column: "refresh.suspect", value: a })?,
                    since,
                }),
                _ => None,
            };
            out.push(RefreshCandidate {
                id,
                upload_date,
                added_at,
                checked_at,
                suspect,
                availability,
                missing_since,
                missing_slow,
                asked_at,
            });
        }
        Ok(out)
    }

    /// A refresh got a definite answer: record the check, forget any suspicion.
    /// Puts `id` in the next refresh (`true`), or takes it out. Asking twice keeps the first time.
    pub fn refresh_ask(&self, id: &VideoId, asked: bool, now: i64) -> Result<(), StoreError> {
        if asked {
            self.db.execute("INSERT OR IGNORE INTO refresh_asked (video_id, at) VALUES (?1, ?2)", params![id.as_str(), now])?;
        } else {
            self.db.execute("DELETE FROM refresh_asked WHERE video_id = ?1", [id.as_str()])?;
        }
        Ok(())
    }

    /// What the watch page says about the refresh of `id`: when it was last looked at (unix seconds; `None`: not
    /// since the download), and whether it waits in the next refresh.
    pub fn refresh_state(&self, id: &VideoId) -> Result<(Option<i64>, bool), StoreError> {
        let checked = self
            .db
            .query_row("SELECT checked_at FROM refresh WHERE video_id = ?1", [id.as_str()], |r| r.get::<_, Option<i64>>(0))
            .optional()?
            .flatten();
        let asked = self.db.query_row("SELECT count(*) FROM refresh_asked WHERE video_id = ?1", [id.as_str()], |r| r.get::<_, i64>(0))? > 0;
        Ok((checked, asked))
    }

    pub fn refresh_checked(&self, id: &VideoId, now: i64) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO refresh (video_id, checked_at, suspect, suspect_since) VALUES (?1, ?2, NULL, NULL)
             ON CONFLICT(video_id) DO UPDATE SET checked_at = excluded.checked_at, suspect = NULL, suspect_since = NULL",
            params![id.as_str(), now],
        )?;
        self.refresh_ask(id, false, now) // looked at: out of the queue
    }

    /// A first "gone" answer: remember it for the confirming second look. Keeps the original `since` when
    /// the same verdict is already waiting.
    pub fn refresh_suspect(&self, id: &VideoId, s: Suspect) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO refresh (video_id, checked_at, suspect, suspect_since) VALUES (?1, NULL, ?2, ?3)
             ON CONFLICT(video_id) DO UPDATE SET
                suspect_since = CASE WHEN suspect IS excluded.suspect THEN suspect_since ELSE excluded.suspect_since END,
                suspect = excluded.suspect",
            params![id.as_str(), s.availability.as_str(), s.since],
        )?;
        self.refresh_ask(id, false, s.since) // an answer, even a doubtful one: out of the queue
    }

    /// A video's history, oldest first (from `<stem>.history.jsonl`, via the index).
    pub fn history(&self, id: &VideoId) -> Result<Vec<HistoryLine>, StoreError> {
        let mut st = self.db.prepare("SELECT line FROM history WHERE video_id = ?1 ORDER BY at")?;
        let lines = st.query_map([id.as_str()], |r| r.get::<_, String>(0))?;
        lines
            .map(|l| {
                let l = l?;
                serde_json::from_str(&l).map_err(|_| StoreError::Corrupt { column: "history.line", value: l })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::Store;
    use crate::refresh::Suspect;
    use crate::tests::entry;
    use tubekeep_core::Availability;
    use tubekeep_files::{Change, Changes, HistoryLine};

    #[test]
    fn history_and_effective_availability_survive_rebuild() {
        let s = Store::open_in_memory().expect("open");
        let mut e = entry("jNQXAC9IVRw", "Me at the zoo", "20050424");
        e.history.push(HistoryLine {
            at: "2027-02-10T08:30:00Z".into(),
            changes: Changes { availability: Some(Change { was: Availability::Public, now: Availability::Deleted }), ..Changes::default() },
            snapshot: None,
        });
        s.upsert(&e).expect("upsert");
        let id = e.info.id.clone();
        assert_eq!(s.list().expect("list")[0].availability, Availability::Deleted, "the history line wins over info.json");
        assert_eq!(s.history(&id).expect("history"), e.history);
        assert_eq!(s.location(&id).expect("loc"), Some(("jawed [UC4QobU6STFB0P71PMvOGN5A]".into(), "Me at the zoo [jNQXAC9IVRw]".into())));

        s.refresh_suspect(&id, Suspect { availability: Availability::Private, since: 100 }).expect("suspect");
        s.refresh_suspect(&id, Suspect { availability: Availability::Private, since: 200 }).expect("same again");
        let c = s.refresh_candidates().expect("cands");
        assert_eq!(c[0].suspect, Some(Suspect { availability: Availability::Private, since: 100 }), "the first answer's time is kept");
        s.refresh_suspect(&id, Suspect { availability: Availability::Deleted, since: 300 }).expect("other verdict");
        assert_eq!(s.refresh_candidates().expect("cands")[0].suspect.map(|x| x.since), Some(300));

        let before = s.snapshot().expect("snap");
        s.rebuild(std::slice::from_ref(&e)).expect("rebuild");
        assert_eq!(s.snapshot().expect("snap"), before, "history is index data, rebuilt from the entry");
        assert!(s.refresh_candidates().expect("cands")[0].suspect.is_some(), "schedule bookkeeping survives rebuild");

        s.refresh_checked(&id, 400).expect("checked");
        let c = s.refresh_candidates().expect("cands");
        assert_eq!((c[0].checked_at, c[0].suspect), (Some(400), None));
    }
}

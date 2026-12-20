//! What a video still lacks of what the settings want (schema step 19): the refresh's "missing" group.

use crate::{Store, StoreError};
use rusqlite::{OptionalExtension, params};
use tubekeep_core::VideoId;

/// One video's gap: subtitle tracks (stored labels) and whether its comments are missing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Missing {
    pub tracks: Vec<String>,
    pub comments: bool,
}

impl Missing {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && !self.comments
    }
}

/// Where a recorded gap goes in the missing group's line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// Worked out (a download, the library-wide pass): a gap already waiting keeps its place.
    Keep,
    /// A refresh tried and the gap is still there: to the back of the line.
    Back,
}

/// Which of the missing group's two lanes a gap waits in (schema step 21).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// Something failed lately (YouTube refused a track or the comments) or a new download's translations: a few
    /// a night, within the subtitle budget.
    Soon,
    /// Old videos that never had a track the settings now want: bit by bit, `slow_per_night` a night. Recording a
    /// gap as slow never moves one that waits in the soon lane.
    Slow,
}

/// Library-wide: how many videos lack something, and what.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct MissingTotals {
    pub videos: u64,
    /// Of `videos`, those in the slow lane.
    pub slow: u64,
    pub tracks: u64,
    pub videos_without_comments: u64,
}

impl Store {
    /// Records what `id` lacks now (an empty gap removes the row). The missing group goes oldest `since` first:
    /// a gap only worked out ([`Turn::Keep`]) keeps its place, a gap a refresh just tried and could not fill
    /// ([`Turn::Back`]) goes to the back of the line, so gaps YouTube never fills cannot hold up the others.
    pub fn missing_set(&self, id: &VideoId, m: &Missing, now: i64, turn: Turn, lane: Lane) -> Result<(), StoreError> {
        if m.is_empty() {
            self.db.execute("DELETE FROM wanted_missing WHERE video_id = ?1", [id.as_str()])?;
            return Ok(());
        }
        let back = matches!(turn, Turn::Back);
        let slow = matches!(lane, Lane::Slow);
        self.db.execute(
            "INSERT INTO wanted_missing (video_id, tracks, comments, since, slow) VALUES (?1, ?2, ?3, ?4, ?6)
             ON CONFLICT(video_id) DO UPDATE SET tracks = excluded.tracks, comments = excluded.comments,
               since = CASE WHEN ?5 THEN excluded.since ELSE since END,
               slow = CASE WHEN ?6 THEN slow ELSE 0 END",
            params![id.as_str(), m.tracks.join(","), m.comments, now, back, slow],
        )?;
        Ok(())
    }

    pub fn missing(&self, id: &VideoId) -> Result<Missing, StoreError> {
        let row = self
            .db
            .query_row("SELECT tracks, comments FROM wanted_missing WHERE video_id = ?1", [id.as_str()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
            })
            .optional()?;
        Ok(row.map_or_else(Missing::default, |(t, comments)| Missing { tracks: split(&t), comments }))
    }

    pub fn missing_totals(&self) -> Result<MissingTotals, StoreError> {
        let rows: Vec<(String, bool, bool)> = {
            let mut st = self.db.prepare("SELECT m.tracks, m.comments, m.slow FROM wanted_missing m JOIN videos v ON v.id = m.video_id")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
        };
        Ok(MissingTotals {
            videos: rows.len() as u64,
            slow: rows.iter().filter(|(_, _, s)| *s).count() as u64,
            tracks: rows.iter().map(|(t, _, _)| split(t).len() as u64).sum(),
            videos_without_comments: rows.iter().filter(|(_, c, _)| *c).count() as u64,
        })
    }
}

fn split(tracks: &str) -> Vec<String> {
    tracks.split(',').filter(|t| !t.is_empty()).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::{Lane, Missing, Turn};
    use crate::Store;
    use crate::tests::entry;
    use tubekeep_core::VideoId;

    #[test]
    fn a_gap_keeps_its_first_day_and_goes_when_filled() {
        let s = Store::open_in_memory().expect("store");
        s.upsert(&entry("aaaaaaaaaaa", "A", "20261201")).expect("upsert");
        let id: VideoId = "aaaaaaaaaaa".parse().expect("id");
        let gap = Missing { tracks: vec!["de.auto".into(), "fr.auto".into()], comments: true };
        s.missing_set(&id, &gap, 100, Turn::Keep, Lane::Soon).expect("set");
        s.missing_set(&id, &Missing { tracks: vec!["fr.auto".into()], comments: true }, 200, Turn::Keep, Lane::Soon).expect("smaller");
        assert_eq!(s.missing(&id).expect("get").tracks, ["fr.auto"]);
        let c = s.refresh_candidates().expect("candidates");
        assert_eq!(c[0].missing_since, Some(100), "worked out again: keeps its place");
        s.missing_set(&id, &Missing { tracks: vec!["fr.auto".into()], comments: true }, 250, Turn::Back, Lane::Soon).expect("tried");
        assert_eq!(s.refresh_candidates().expect("candidates")[0].missing_since, Some(250), "tried and still there: to the back");
        s.missing_set(&id, &Missing { tracks: vec!["fr.auto".into()], comments: true }, 260, Turn::Keep, Lane::Slow).expect("slow");
        assert!(!s.refresh_candidates().expect("candidates")[0].missing_slow, "slow never moves a gap out of the soon lane");
        let t = s.missing_totals().expect("totals");
        assert_eq!((t.videos, t.tracks, t.videos_without_comments), (1, 1, 1));
        s.missing_set(&id, &Missing::default(), 300, Turn::Back, Lane::Soon).expect("filled");
        assert_eq!(s.missing(&id).expect("get"), Missing::default());
        assert_eq!(s.refresh_candidates().expect("candidates")[0].missing_since, None);
        s.missing_set(&id, &gap, 400, Turn::Keep, Lane::Soon).expect("again");
        assert!(s.video_delete(&id, None).expect("delete"));
        assert_eq!(s.missing_totals().expect("totals").videos, 0, "a deleted video takes its gap along");
    }
}

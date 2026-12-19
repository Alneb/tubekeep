//! What the Jellyfin sync needs from the index: a user's whole watching state at once, writing it exactly as
//! Jellyfin has it, and the state both sides last agreed on (so a change on one side is told apart from an
//! old value on the other). The agreed state is bookkeeping, not user state: lost (a rebuild), the next sync
//! merges both sides instead (watched on either side stays watched).

use crate::{Store, StoreError};
use rusqlite::params;
use std::collections::HashMap;
use tubekeep_core::VideoId;

/// One side's state of one video, as the sync compares it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncState {
    pub watched: bool,
    pub position_s: f64,
}

impl Store {
    /// Every video in the index (the ids Jellyfin's items are matched against).
    pub fn video_id_set(&self) -> Result<std::collections::HashSet<String>, StoreError> {
        let mut st = self.db.prepare("SELECT id FROM videos")?;
        let ids = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// A user's state of every video they have one for, with when it last changed (RFC 3339).
    pub fn user_states(&self, user: &str) -> Result<HashMap<String, (SyncState, String)>, StoreError> {
        let mut st = self.db.prepare("SELECT video_id, position_s, watched_at IS NOT NULL, updated_at FROM user_video WHERE user = ?1")?;
        let rows = st
            .query_map([user], |r| {
                Ok((r.get::<_, String>(0)?, (SyncState { position_s: r.get(1)?, watched: r.get(2)? }, r.get::<_, String>(3)?)))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Sets a user's state to exactly this (a watched date already there is kept).
    pub fn put_user_state(&self, user: &str, id: &VideoId, s: SyncState, now: &str) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO user_video (user, video_id, position_s, watched_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(user, video_id) DO UPDATE SET position_s = excluded.position_s,
                 watched_at = CASE WHEN excluded.watched_at IS NULL THEN NULL ELSE COALESCE(user_video.watched_at, excluded.watched_at) END,
                 updated_at = excluded.updated_at",
            params![user, id.as_str(), s.position_s, s.watched.then_some(now), now],
        )?;
        Ok(())
    }

    /// The state the two sides last agreed on, per video, for one pair of users, with the Jellyfin item it was
    /// agreed with ('' for agreements older than that).
    pub fn jellyfin_agreed(&self, user: &str, jf_user: &str) -> Result<HashMap<String, (SyncState, String)>, StoreError> {
        let mut st =
            self.db.prepare("SELECT video_id, watched, position_s, jf_item FROM jellyfin_sync WHERE user = ?1 AND jf_user = ?2")?;
        let rows = st
            .query_map(params![user, jf_user], |r| {
                Ok((r.get::<_, String>(0)?, (SyncState { watched: r.get(1)?, position_s: r.get(2)? }, r.get::<_, String>(3)?)))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Records agreed states, `(video, Jellyfin item, state)` (one transaction).
    pub fn jellyfin_agree(&self, user: &str, jf_user: &str, rows: &[(String, String, SyncState)]) -> Result<(), StoreError> {
        let tx = self.db.unchecked_transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT INTO jellyfin_sync (user, jf_user, video_id, watched, position_s, jf_item) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(user, jf_user, video_id) DO UPDATE SET watched = excluded.watched, position_s = excluded.position_s,
                   jf_item = excluded.jf_item",
            )?;
            for (id, item, s) in rows {
                st.execute(params![user, jf_user, id, s.watched, s.position_s, item])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

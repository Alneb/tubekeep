//! Per-user watching state: playback position and watched date, keyed by the proxy's user name.

use crate::{ROW_SELECT, Store, StoreError, VideoRow};
use rusqlite::{OptionalExtension, params};
use tubekeep_core::VideoId;
use tubekeep_core::watch::{MIN_SAVED_POSITION_S, is_watched};

/// One user's state for one video.
#[derive(Debug, Clone, PartialEq)]
pub struct UserVideo {
    pub position_s: f64,
    /// RFC 3339, when it was (last) marked watched; `None` = not watched.
    pub watched_at: Option<String>,
}

impl Store {
    /// Records a playback position. Returns `true` when this position made the video count as watched
    /// ([`is_watched`]), so the UI can update without asking again. Positions under 5 s are ignored.
    pub fn save_progress(&self, user: &str, id: &VideoId, position_s: f64, now: &str) -> Result<bool, StoreError> {
        let duration: Option<i64> = self
            .db
            .query_row("SELECT duration_s FROM videos WHERE id = ?1", [id.as_str()], |r| r.get(0))
            .optional()?
            .ok_or_else(|| StoreError::NoSuchVideo(id.to_string()))?;
        if position_s < MIN_SAVED_POSITION_S {
            // Not "started" — but a saved spot from before is gone (started over and left at the beginning).
            self.db.execute(
                "UPDATE user_video SET position_s = 0, updated_at = ?3 WHERE user = ?1 AND video_id = ?2 AND position_s > 0",
                params![user, id.as_str(), now],
            )?;
            return Ok(false);
        }
        let watched_now = is_watched(position_s, duration.map(|d| d as f64));
        let already: Option<String> = self.user_video(user, id)?.and_then(|u| u.watched_at);
        self.db.execute(
            "INSERT INTO user_video (user, video_id, position_s, watched_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(user, video_id) DO UPDATE SET position_s = excluded.position_s,
                 watched_at = COALESCE(user_video.watched_at, excluded.watched_at), updated_at = excluded.updated_at",
            params![user, id.as_str(), position_s, watched_now.then_some(now), now],
        )?;
        Ok(watched_now && already.is_none())
    }

    /// Marks watched (position kept) or unwatched (position cleared too).
    pub fn set_watched(&self, user: &str, id: &VideoId, watched: bool, now: &str) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO user_video (user, video_id, position_s, watched_at, updated_at) VALUES (?1, ?2, 0, ?3, ?4)
             ON CONFLICT(user, video_id) DO UPDATE SET watched_at = excluded.watched_at,
                 position_s = CASE WHEN excluded.watched_at IS NULL THEN 0 ELSE user_video.position_s END,
                 updated_at = excluded.updated_at",
            params![user, id.as_str(), watched.then_some(now), now],
        )?;
        Ok(())
    }

    pub fn user_video(&self, user: &str, id: &VideoId) -> Result<Option<UserVideo>, StoreError> {
        Ok(self
            .db
            .query_row("SELECT position_s, watched_at FROM user_video WHERE user = ?1 AND video_id = ?2", params![user, id.as_str()], |r| {
                Ok(UserVideo { position_s: r.get(0)?, watched_at: r.get(1)? })
            })
            .optional()?)
    }

    /// The state of several videos at once (a page of cards); videos without any state are left out.
    pub fn user_videos(&self, user: &str, ids: &[VideoId]) -> Result<Vec<(VideoId, UserVideo)>, StoreError> {
        let mut out = Vec::new();
        for id in ids {
            if let Some(u) = self.user_video(user, id)? {
                out.push((id.clone(), u));
            }
        }
        Ok(out)
    }

    /// Started, not finished, most recent first ("Continue watching").
    pub fn continue_watching(&self, user: &str, limit: u32) -> Result<Vec<VideoRow>, StoreError> {
        self.rows(
            &format!(
                "{ROW_SELECT} JOIN user_video u ON u.video_id = v.id
                 WHERE u.user = ?1 AND u.watched_at IS NULL AND u.position_s >= ?2
                 ORDER BY u.updated_at DESC LIMIT ?3"
            ),
            params![user, MIN_SAVED_POSITION_S, limit],
        )
    }

    /// The user's history: every video they played or marked watched, most recent first, one page
    /// (`offset`, `limit`) and the total.
    pub fn watch_history(&self, user: &str, offset: u32, limit: u32) -> Result<(Vec<VideoRow>, usize), StoreError> {
        let total: i64 = self.db.query_row(
            "SELECT count(*) FROM user_video u JOIN videos v ON v.id = u.video_id
             WHERE u.user = ?1 AND (u.watched_at IS NOT NULL OR u.position_s > 0)",
            params![user],
            |r| r.get(0),
        )?;
        let rows = self.rows(
            &format!(
                "{ROW_SELECT} JOIN user_video u ON u.video_id = v.id
                 WHERE u.user = ?1 AND (u.watched_at IS NOT NULL OR u.position_s > 0)
                 ORDER BY u.updated_at DESC, v.id LIMIT ?2 OFFSET ?3"
            ),
            params![user, limit, offset],
        )?;
        Ok((rows, usize::try_from(total).unwrap_or(0)))
    }

    /// Puts a video on the user's Watch later list (`on`), or takes it off. True if anything changed.
    pub fn set_later(&self, user: &str, id: &VideoId, on: bool, now: &str) -> Result<bool, StoreError> {
        let n = if on {
            if self.video(id)?.is_none() {
                return Err(StoreError::NoSuchVideo(id.to_string()));
            }
            self.db
                .execute("INSERT OR IGNORE INTO later (user, video_id, added_at) VALUES (?1, ?2, ?3)", params![user, id.as_str(), now])?
        } else {
            self.db.execute("DELETE FROM later WHERE user = ?1 AND video_id = ?2", params![user, id.as_str()])?
        };
        Ok(n > 0)
    }

    /// Puts a video on the user's Watch later list before it is in the library (added to the queue with
    /// "Watch later"): the list joins the videos, so it shows there once downloaded.
    pub fn later_ahead(&self, user: &str, id: &VideoId, now: &str) -> Result<(), StoreError> {
        self.db.execute("INSERT OR IGNORE INTO later (user, video_id, added_at) VALUES (?1, ?2, ?3)", params![user, id.as_str(), now])?;
        Ok(())
    }

    /// A video taken out of the queue before it was downloaded leaves every Watch later list too.
    pub fn later_forget_absent(&self, id: &VideoId) -> Result<(), StoreError> {
        self.db.execute("DELETE FROM later WHERE video_id = ?1 AND NOT EXISTS (SELECT 1 FROM videos WHERE id = ?1)", [id.as_str()])?;
        Ok(())
    }

    /// Whether the video is on the user's Watch later list.
    pub fn is_later(&self, user: &str, id: &VideoId) -> Result<bool, StoreError> {
        let n: i64 =
            self.db.query_row("SELECT count(*) FROM later WHERE user = ?1 AND video_id = ?2", params![user, id.as_str()], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// The user's Watch later list, oldest first (a queue to work through), one page and the total.
    pub fn watch_later(&self, user: &str, offset: u32, limit: u32) -> Result<(Vec<VideoRow>, usize), StoreError> {
        let total: i64 =
            self.db.query_row("SELECT count(*) FROM later l JOIN videos v ON v.id = l.video_id WHERE l.user = ?1", params![user], |r| {
                r.get(0)
            })?;
        let rows = self.rows(
            &format!("{ROW_SELECT} JOIN later l ON l.video_id = v.id WHERE l.user = ?1 ORDER BY l.added_at, v.id LIMIT ?2 OFFSET ?3"),
            params![user, limit, offset],
        )?;
        Ok((rows, usize::try_from(total).unwrap_or(0)))
    }

    /// Every Watch later row as `{"user","video","added_at"}`, for the state export.
    pub fn export_later(&self) -> Result<Vec<serde_json::Value>, StoreError> {
        let mut st = self.db.prepare("SELECT user, video_id, added_at FROM later ORDER BY user, added_at")?;
        let rows = st.query_map([], |r| {
            Ok(serde_json::json!({"user": r.get::<_, String>(0)?, "video": r.get::<_, String>(1)?, "added_at": r.get::<_, String>(2)?}))
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Restores exported Watch later rows (what is already there stays). Returns how many were added.
    pub fn import_later(&self, rows: &[serde_json::Value]) -> Result<usize, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let mut n = 0;
        for r in rows {
            let field = |k: &str| r.get(k).and_then(serde_json::Value::as_str);
            if let (Some(user), Some(video), Some(at)) = (field("user"), field("video"), field("added_at")) {
                n += tx.execute("INSERT OR IGNORE INTO later (user, video_id, added_at) VALUES (?1, ?2, ?3)", params![user, video, at])?;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// Every user's state as JSON lines `{"user","video","position_s","watched_at","updated_at"}` — the export
    /// written next to the library so a rebuilt index loses nothing (PLAN: state that is not YouTube's).
    pub fn export_user_state(&self) -> Result<Vec<serde_json::Value>, StoreError> {
        let mut st =
            self.db.prepare("SELECT user, video_id, position_s, watched_at, updated_at FROM user_video ORDER BY user, video_id")?;
        let rows = st.query_map([], |r| {
            Ok(serde_json::json!({
                "user": r.get::<_, String>(0)?, "video": r.get::<_, String>(1)?, "position_s": r.get::<_, f64>(2)?,
                "watched_at": r.get::<_, Option<String>>(3)?, "updated_at": r.get::<_, String>(4)?,
            }))
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Restores an export (newer `updated_at` wins over what is already there).
    pub fn import_user_state(&self, rows: &[serde_json::Value]) -> Result<usize, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let mut n = 0;
        for r in rows {
            let s = |k: &str| r.get(k).and_then(serde_json::Value::as_str);
            let (Some(user), Some(video), Some(updated)) = (s("user"), s("video"), s("updated_at")) else { continue };
            if video.parse::<VideoId>().is_err() {
                continue;
            }
            n += tx.execute(
                "INSERT INTO user_video (user, video_id, position_s, watched_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(user, video_id) DO UPDATE SET position_s = excluded.position_s,
                     watched_at = excluded.watched_at, updated_at = excluded.updated_at
                 WHERE excluded.updated_at > user_video.updated_at",
                params![user, video, r.get("position_s").and_then(serde_json::Value::as_f64).unwrap_or(0.0), s("watched_at"), updated],
            )?;
        }
        tx.commit()?;
        Ok(n)
    }
}

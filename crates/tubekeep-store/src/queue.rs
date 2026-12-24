//! The download queue: what to fetch next, what is ignored, what failed and why.

use crate::{Store, StoreError};
use rusqlite::{OptionalExtension, params};
use tubekeep_core::watch::QueueState;
use tubekeep_core::{Keep, YtVideoId};

#[derive(Debug, Clone, PartialEq)]
pub struct QueueItem {
    pub id: YtVideoId,
    pub title: String,
    pub channel_name: String,
    pub state: QueueState,
    /// What the video becomes once downloaded.
    pub keep: Keep,
    pub added_at: String,
    pub added_by: Option<String>,
    /// Failed attempts so far (transient errors only; reset by a human retry).
    pub attempts: u32,
    /// Set while a pending item waits after a transient error: not before then, and why.
    pub waiting: Option<Waiting>,
    /// Download the best audio stream only (no video).
    pub audio_only: bool,
    /// The video is already kept and only its media file is to be downloaded again, at most this high (the
    /// smaller side, as yt-dlp's `res`): every sidecar stays (Statistics → Big files).
    pub replace_height: Option<u32>,
}

/// A pending item that is held back after a transient failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// Unix seconds.
    pub until: i64,
    pub last_error: String,
}

impl QueueItem {
    /// A fresh pending item (what `add` creates). Title and channel may be empty until the first probe.
    pub fn pending(id: YtVideoId, keep: Keep, priority: bool, added_at: String, added_by: Option<String>) -> QueueItem {
        QueueItem {
            id,
            title: String::new(),
            channel_name: String::new(),
            state: QueueState::Pending { priority },
            keep,
            added_at,
            added_by,
            attempts: 0,
            waiting: None,
            audio_only: false,
            replace_height: None,
        }
    }
}

/// What [`Store::queue_add`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    Queued,
    InLibrary,
    /// Waiting in the queue already: left as it is (its title, attempts and place), only moved first when
    /// asked to download first.
    AlreadyQueued,
    /// Deleted and ignored earlier: a human "retry" in the queue brings it back, a plain add does not.
    Ignored,
}

impl Store {
    /// Queues a new item (`add`): refused for a video in the library or one that was deleted and ignored.
    /// Adding again what is already queued never replaces its row (that would drop what a scan or a probe
    /// filled in and its attempts); a failed one is retried.
    pub fn queue_add(&self, item: &QueueItem) -> Result<Added, StoreError> {
        if self.contains(&item.id)? {
            return Ok(Added::InLibrary);
        }
        match self.queue_get(&item.id)?.map(|q| q.state) {
            Some(QueueState::Ignored) => Ok(Added::Ignored),
            Some(QueueState::Failed { .. }) => {
                self.queue_set_state(&item.id, &item.state)?;
                Ok(Added::Queued)
            }
            Some(QueueState::Pending { priority }) => {
                if item.state == (QueueState::Pending { priority: true }) && !priority {
                    self.db.execute("UPDATE queue SET state = 'priority' WHERE video_id = ?1", [item.id.as_str()])?;
                }
                Ok(Added::AlreadyQueued)
            }
            None => Ok(if self.queue_put(item, false)? { Added::Queued } else { Added::InLibrary }),
        }
    }

    /// Adds or replaces an item. A video already in the library is refused unless `force` (re-download).
    pub fn queue_put(&self, item: &QueueItem, force: bool) -> Result<bool, StoreError> {
        if !force && self.contains(&item.id)? {
            return Ok(false);
        }
        let message = match (&item.state, &item.waiting) {
            (QueueState::Failed { message }, _) => Some(message.as_str()),
            (_, Some(w)) => Some(w.last_error.as_str()),
            _ => None,
        };
        self.db.execute(
            "INSERT OR REPLACE INTO queue
                (video_id, title, channel_name, state, message, keep, added_at, added_by, attempts, retry_at, audio_only, replace_height)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                item.id.as_str(),
                item.title,
                item.channel_name,
                item.state.code(),
                message,
                item.keep.to_code(),
                item.added_at,
                item.added_by,
                item.attempts,
                item.waiting.as_ref().map(|w| w.until),
                item.audio_only,
                item.replace_height,
            ],
        )?;
        Ok(true)
    }

    /// Sets the state. Any waiting period ends; moving an item back to pending (a human "retry") also
    /// clears its attempt count.
    pub fn queue_set_state(&self, id: &YtVideoId, state: &QueueState) -> Result<(), StoreError> {
        let message = match state {
            QueueState::Failed { message } => Some(message.as_str()),
            _ => None,
        };
        self.db.execute(
            "UPDATE queue SET state = ?2, message = ?3, retry_at = NULL,
                    attempts = CASE WHEN ?2 IN ('pending', 'priority') THEN 0 ELSE attempts END
             WHERE video_id = ?1",
            params![id.as_str(), state.code(), message],
        )?;
        Ok(())
    }

    /// Holds a pending item back until `until` (unix seconds) after a transient error, counting the attempt.
    pub fn queue_wait(&self, id: &YtVideoId, until: i64, last_error: &str) -> Result<(), StoreError> {
        self.db.execute(
            "UPDATE queue SET attempts = attempts + 1, retry_at = ?2, message = ?3 WHERE video_id = ?1",
            params![id.as_str(), until, last_error],
        )?;
        Ok(())
    }

    /// Holds a pending item back until `until` for a reason that is not a failure (a live stream that has
    /// not ended): the attempt count is left alone.
    pub fn queue_postpone(&self, id: &YtVideoId, until: i64, reason: &str) -> Result<(), StoreError> {
        self.db.execute("UPDATE queue SET retry_at = ?2, message = ?3 WHERE video_id = ?1", params![id.as_str(), until, reason])?;
        Ok(())
    }

    /// Fills in what the first probe learned (an item added by id alone has no title yet).
    pub fn queue_describe(&self, id: &YtVideoId, title: &str, channel_name: &str) -> Result<(), StoreError> {
        self.db.execute("UPDATE queue SET title = ?2, channel_name = ?3 WHERE video_id = ?1", params![id.as_str(), title, channel_name])?;
        Ok(())
    }

    /// Notes the subscription that queued the item (unsubscribing takes it out again).
    pub fn queue_from(&self, id: &YtVideoId, subscription: &str) -> Result<(), StoreError> {
        self.db.execute("UPDATE queue SET subscription = ?2 WHERE video_id = ?1", [id.as_str(), subscription])?;
        Ok(())
    }

    /// Takes every item in one state (`pending`, `priority`, `failed`, `ignored`) out of the queue; returns how many.
    pub fn queue_clear(&self, state: &str) -> Result<usize, StoreError> {
        Ok(self.db.execute("DELETE FROM queue WHERE state = ?1", [state])?)
    }

    pub fn queue_remove(&self, id: &YtVideoId) -> Result<(), StoreError> {
        self.db.execute("DELETE FROM queue WHERE video_id = ?1", [id.as_str()])?;
        Ok(())
    }

    /// The next item to download at `now` (unix seconds): priority first, then oldest added. Failed and
    /// ignored items are skipped (TA's rule: an error waits for a human "retry"), and so are items still
    /// waiting after a transient error.
    pub fn queue_next(&self, now: i64) -> Result<Option<QueueItem>, StoreError> {
        self.queue_next_in(now, false)
    }

    /// [`queue_next`](Self::queue_next), the newest added first when `newest_first`.
    pub fn queue_next_in(&self, now: i64, newest_first: bool) -> Result<Option<QueueItem>, StoreError> {
        let id: Option<String> = self
            .db
            .query_row(
                &format!(
                    "SELECT video_id FROM queue
                     WHERE state IN ('priority', 'pending') AND (retry_at IS NULL OR retry_at <= ?1)
                     ORDER BY {} LIMIT 1",
                    order(newest_first)
                ),
                [now],
                |r| r.get(0),
            )
            .optional()?;
        match id {
            Some(id) => self.queue_get(&id.parse().map_err(|_| StoreError::Corrupt { column: "queue.video_id", value: id })?),
            None => Ok(None),
        }
    }

    pub fn queue_get(&self, id: &YtVideoId) -> Result<Option<QueueItem>, StoreError> {
        Ok(self.queue_where("WHERE video_id = ?1", params![id.as_str()])?.into_iter().next())
    }

    /// Every item, in download order (oldest added first).
    pub fn queue_list(&self) -> Result<Vec<QueueItem>, StoreError> {
        self.queue_where("", [])
    }

    /// Every item in download order, the newest added first when `newest_first`.
    pub fn queue_list_in(&self, newest_first: bool) -> Result<Vec<QueueItem>, StoreError> {
        let mut items = self.queue_list()?;
        if newest_first {
            // Priority first either way; within each, the newest added first (the SQL order, reversed per group).
            items.sort_by(|a, b| {
                let p = |i: &QueueItem| i.state == (QueueState::Pending { priority: true });
                p(b).cmp(&p(a)).then_with(|| b.added_at.cmp(&a.added_at)).then_with(|| a.id.as_str().cmp(b.id.as_str()))
            });
        }
        Ok(items)
    }

    /// How many items a run could still download now or later (pending, including the waiting ones).
    pub fn queue_pending_count(&self) -> Result<usize, StoreError> {
        let n: i64 = self.db.query_row("SELECT count(*) FROM queue WHERE state IN ('priority', 'pending')", [], |r| r.get(0))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    fn queue_where<P: rusqlite::Params>(&self, filter: &str, p: P) -> Result<Vec<QueueItem>, StoreError> {
        let mut st = self.db.prepare(&format!(
            "SELECT video_id, title, channel_name, state, message, keep, added_at, added_by, attempts, retry_at, audio_only, replace_height
             FROM queue {filter}
             ORDER BY state = 'priority' DESC, added_at, video_id"
        ))?;
        let raw = st.query_map(p, |r| {
            let head = (r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?);
            Ok((
                head,
                r.get::<_, String>(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get::<_, u32>(8)?,
                r.get::<_, Option<i64>>(9)?,
                (r.get::<_, bool>(10)?, r.get::<_, Option<u32>>(11)?),
            ))
        })?;
        raw.map(|row| {
            let ((id, title, channel_name, state, message), keep, added_at, added_by, attempts, retry_at, (audio_only, replace_height)) =
                row?;
            let waiting = match (state.as_str(), retry_at) {
                ("pending" | "priority", Some(until)) => Some(Waiting { until, last_error: message.clone().unwrap_or_default() }),
                _ => None,
            };
            Ok(QueueItem {
                id: id.parse().map_err(|_| StoreError::Corrupt { column: "queue.video_id", value: id.clone() })?,
                state: QueueState::from_code(&state, message).ok_or(StoreError::Corrupt { column: "queue.state", value: state })?,
                keep: keep.parse().map_err(|_| StoreError::Corrupt { column: "queue.keep", value: keep })?,
                title,
                channel_name,
                added_at,
                added_by,
                attempts,
                waiting,
                audio_only,
                replace_height,
            })
        })
        .collect()
    }
}

/// The download order: "next" items first, then by when they were added.
fn order(newest_first: bool) -> &'static str {
    if newest_first { "state = 'priority' DESC, added_at DESC, video_id" } else { "state = 'priority' DESC, added_at, video_id" }
}

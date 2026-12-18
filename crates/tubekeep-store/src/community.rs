//! Data from the community services (SponsorBlock, Return YouTube Dislike), as fetched. The store keeps it
//! as given — SponsorBlock segments as the JSON the player reads — so this crate does not depend on the
//! network crate; the typed view lives in `tubekeep-net`. Like the rest of migration 2–3's tables this
//! survives `rebuild`, and the same data sits next to each video in `<stem>.community.json`.

use crate::{Store, StoreError};
use rusqlite::{OptionalExtension, params};
use tubekeep_core::VideoId;

/// Return YouTube Dislike's numbers for one video, when they were fetched.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredVotes {
    pub fetched_at: String,
    pub likes: u64,
    pub dislikes: u64,
    pub rating: f64,
}

impl Store {
    /// Replaces a video's SponsorBlock segments (`segments_json`: a JSON array, possibly empty — an empty
    /// list is an answer too: "checked, none", which the refresh schedule must tell apart from "never asked").
    pub fn sponsorblock_put(&self, id: &VideoId, fetched_at: &str, segments_json: &str) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT OR REPLACE INTO sponsorblock (video_id, fetched_at, segments) VALUES (?1, ?2, ?3)",
            params![id.as_str(), fetched_at, segments_json],
        )?;
        Ok(())
    }

    /// `(fetched_at, segments_json)`, or `None` if SponsorBlock was never asked about this video.
    pub fn sponsorblock_get(&self, id: &VideoId) -> Result<Option<(String, String)>, StoreError> {
        Ok(self
            .db
            .query_row("SELECT fetched_at, segments FROM sponsorblock WHERE video_id = ?1", [id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    pub fn votes_put(&self, id: &VideoId, v: &StoredVotes) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT OR REPLACE INTO votes (video_id, fetched_at, likes, dislikes, rating) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id.as_str(),
                v.fetched_at,
                i64::try_from(v.likes).unwrap_or(i64::MAX),
                i64::try_from(v.dislikes).unwrap_or(i64::MAX),
                v.rating
            ],
        )?;
        Ok(())
    }

    pub fn votes_get(&self, id: &VideoId) -> Result<Option<StoredVotes>, StoreError> {
        Ok(self
            .db
            .query_row("SELECT fetched_at, likes, dislikes, rating FROM votes WHERE video_id = ?1", [id.as_str()], |r| {
                Ok(StoredVotes {
                    fetched_at: r.get(0)?,
                    likes: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    dislikes: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    rating: r.get(3)?,
                })
            })
            .optional()?)
    }
}

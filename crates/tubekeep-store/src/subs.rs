//! Subscriptions (channels and playlists a scan looks at), the scheduler's bookkeeping, and index backups.

use crate::{Store, StoreError};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tubekeep_core::{Keep, Limits};

/// What a subscription follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubKind {
    Channel,
    Playlist,
}

impl SubKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SubKind::Channel => "channel",
            SubKind::Playlist => "playlist",
        }
    }

    fn parse(s: &str) -> Option<SubKind> {
        match s {
            "channel" => Some(SubKind::Channel),
            "playlist" => Some(SubKind::Playlist),
            _ => None,
        }
    }
}

/// One subscription. `id` is the channel id (`UC…`) or the playlist id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub id: String,
    pub kind: SubKind,
    pub name: String,
    /// What its videos become.
    pub keep: Keep,
    /// Its own sizes; missing ones take the library's.
    pub limits: Limits,
    /// Paused subscriptions are not scanned.
    pub active: bool,
    pub added_at: String,
    pub added_by: Option<String>,
    /// The last scan: when (unix seconds), how many videos it queued, and what went wrong if anything did.
    pub scanned_at: Option<i64>,
    pub last_added: u32,
    pub last_error: Option<String>,
}

const SELECT: &str =
    "SELECT id, kind, name, keep, limits, active, added_at, added_by, scanned_at, last_added, last_error FROM subscriptions";

impl Store {
    /// Adds a subscription, or updates name, keep and limits of an existing one (its scan record is kept).
    pub fn sub_put(&self, s: &Subscription) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO subscriptions (id, kind, name, keep, limits, active, added_at, added_by, scanned_at, last_added, last_error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, keep = excluded.keep, limits = excluded.limits,
                 active = excluded.active",
            params![
                s.id,
                s.kind.as_str(),
                s.name,
                s.keep.to_code(),
                serde_json::to_string(&s.limits).unwrap_or_else(|_| "{}".into()),
                s.active,
                s.added_at,
                s.added_by,
                s.scanned_at,
                s.last_added,
                s.last_error
            ],
        )?;
        Ok(())
    }

    pub fn sub_get(&self, id: &str) -> Result<Option<Subscription>, StoreError> {
        let mut all = self.subs_where(&format!("{SELECT} WHERE id = ?1"), [id])?;
        Ok(all.pop())
    }

    /// Every subscription, channels first, then by name.
    pub fn sub_list(&self) -> Result<Vec<Subscription>, StoreError> {
        self.subs_where(&format!("{SELECT} ORDER BY kind, name COLLATE NOCASE"), [])
    }

    /// Returns whether there was one to remove. The videos it brought stay; what it queued and is still waiting
    /// (or failed) leaves the queue. Items queued before the queue remembered its subscription are matched by
    /// channel name and the person who subscribed.
    pub fn sub_remove(&self, id: &str) -> Result<bool, StoreError> {
        let Some(sub) = self.sub_get(id)? else { return Ok(false) };
        self.db.execute(
            "DELETE FROM queue WHERE state IN ('pending', 'priority', 'failed')
               AND (subscription = ?1 OR (subscription IS NULL AND channel_name = ?2 AND added_by IS ?3))",
            params![id, sub.name, sub.added_by],
        )?;
        self.db.execute("DELETE FROM sub_seen WHERE sub_id = ?1", [id])?;
        Ok(self.db.execute("DELETE FROM subscriptions WHERE id = ?1", [id])? > 0)
    }

    /// Whether the next scan queues everything once (older videos too).
    pub fn sub_backfill(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.db.query_row("SELECT backfill FROM subscriptions WHERE id = ?1", [id], |r| r.get(0)).optional()?.unwrap_or(false))
    }

    pub fn sub_set_backfill(&self, id: &str, on: bool) -> Result<(), StoreError> {
        self.db.execute("UPDATE subscriptions SET backfill = ?2 WHERE id = ?1", params![id, on])?;
        Ok(())
    }

    /// Whether this subscription's scans have already seen the video (so it is not new).
    pub fn sub_seen(&self, id: &str, video: &str) -> Result<bool, StoreError> {
        Ok(self.db.query_row("SELECT 1 FROM sub_seen WHERE sub_id = ?1 AND video_id = ?2", [id, video], |_| Ok(())).optional()?.is_some())
    }

    pub fn sub_see(&self, id: &str, videos: &[&str]) -> Result<(), StoreError> {
        let mut st = self.db.prepare_cached("INSERT OR IGNORE INTO sub_seen (sub_id, video_id) VALUES (?1, ?2)")?;
        for v in videos {
            st.execute([id, v])?;
        }
        Ok(())
    }

    pub fn sub_scanned(&self, id: &str, at: i64, added: u32, error: Option<&str>, name: Option<&str>) -> Result<(), StoreError> {
        self.db.execute(
            "UPDATE subscriptions SET scanned_at = ?2, last_added = ?3, last_error = ?4, name = COALESCE(?5, name) WHERE id = ?1",
            params![id, at, added, error, name.filter(|n| !n.is_empty())],
        )?;
        Ok(())
    }

    /// Whether a channel is subscribed (for the channel page's button).
    pub fn is_subscribed(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.db.query_row("SELECT 1 FROM subscriptions WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some())
    }

    /// Whether a video is in the index or the queue (in any state, ignored included): a scan leaves it alone.
    pub fn known(&self, id: &tubekeep_core::VideoId) -> Result<bool, StoreError> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM videos WHERE id = ?1 UNION ALL SELECT 1 FROM queue WHERE video_id = ?1 LIMIT 1",
                [id.as_str()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    fn subs_where<P: rusqlite::Params>(&self, sql: &str, p: P) -> Result<Vec<Subscription>, StoreError> {
        let mut st = self.db.prepare(sql)?;
        let rows = st.query_map(p, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, bool>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<i64>>(8)?,
                r.get::<_, u32>(9)?,
                r.get::<_, Option<String>>(10)?,
            ))
        })?;
        rows.map(|row| {
            let (id, kind, name, keep, limits, active, added_at, added_by, scanned_at, last_added, last_error) = row?;
            Ok(Subscription {
                kind: SubKind::parse(&kind).ok_or(StoreError::Corrupt { column: "subscriptions.kind", value: kind })?,
                keep: keep.parse().map_err(|_| StoreError::Corrupt { column: "subscriptions.keep", value: keep })?,
                limits: serde_json::from_str(&limits).map_err(|_| StoreError::Corrupt { column: "subscriptions.limits", value: limits })?,
                id,
                name,
                active,
                added_at,
                added_by,
                scanned_at,
                last_added,
                last_error,
            })
        })
        .collect()
    }

    /// A small key → value store for the scheduler ("when did the last scan end").
    pub fn meta_get(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self.db.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn meta_set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", [key, value])?;
        Ok(())
    }

    /// A consistent copy of the whole index into `path` (`VACUUM INTO`: safe while the server runs; the
    /// target must not exist).
    /// A consistent copy of the index at `path`, written as `<path>.partial` and renamed when complete: a copy
    /// cut short (a restart during the index move, a crash during the nightly backup) never sits under the real
    /// name, where it would be opened as the index (see [`partial_path`]).
    pub fn backup_to(&self, path: &Path) -> Result<(), StoreError> {
        let partial = partial_path(path);
        let _ = std::fs::remove_file(&partial); // an earlier copy cut short; VACUUM INTO refuses an existing file
        self.db.execute("VACUUM INTO ?1", [partial.to_string_lossy()])?;
        std::fs::rename(&partial, path).map_err(|e| StoreError::Io(format!("{}: {e}", path.display())))?;
        Ok(())
    }
}

/// Where [`Store::backup_to`] writes before the rename: `<path>.partial`.
pub fn partial_path(path: &Path) -> std::path::PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".partial");
    p.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tubekeep_core::Limit;

    fn sub(id: &str, name: &str) -> Subscription {
        Subscription {
            id: id.into(),
            kind: SubKind::Channel,
            name: name.into(),
            keep: Keep::Archive,
            limits: Limits { videos: Some(Limit::Last(5)), ..Limits::default() },
            active: true,
            added_at: "2026-12-18T00:00:00Z".into(),
            added_by: Some("ana".into()),
            scanned_at: None,
            last_added: 0,
            last_error: None,
        }
    }

    #[test]
    fn subscriptions_survive_a_rebuild_and_keep_their_scan_record() {
        let s = Store::open_in_memory().expect("open");
        s.sub_put(&sub("UC4QobU6STFB0P71PMvOGN5A", "jawed")).expect("put");
        s.sub_scanned("UC4QobU6STFB0P71PMvOGN5A", 100, 3, None, Some("jawed (renamed)")).expect("scanned");
        let mut again = sub("UC4QobU6STFB0P71PMvOGN5A", "jawed (renamed)");
        again.keep = Keep::WATCH_LATER_DEFAULT;
        s.sub_put(&again).expect("update");
        s.rebuild(&[]).expect("rebuild");
        let got = s.sub_get("UC4QobU6STFB0P71PMvOGN5A").expect("get").expect("there");
        assert_eq!((got.scanned_at, got.last_added, got.keep), (Some(100), 3, Keep::WATCH_LATER_DEFAULT));
        assert_eq!(got.limits.videos, Some(Limit::Last(5)));
        assert!(s.is_subscribed("UC4QobU6STFB0P71PMvOGN5A").expect("sub"));
        assert!(s.sub_remove("UC4QobU6STFB0P71PMvOGN5A").expect("rm"));
        assert!(s.sub_list().expect("list").is_empty());
    }

    #[test]
    fn meta_and_backup() {
        let dir = tempfile::tempdir().expect("dir");
        let s = Store::open(&dir.path().join("i.db")).expect("open");
        assert_eq!(s.meta_get("x").expect("get"), None);
        s.meta_set("x", "1").expect("set");
        s.meta_set("x", "2").expect("set");
        assert_eq!(s.meta_get("x").expect("get").as_deref(), Some("2"));
        let copy = dir.path().join("copy.db");
        s.backup_to(&copy).expect("backup");
        assert_eq!(Store::open(&copy).expect("copy").meta_get("x").expect("get").as_deref(), Some("2"));
    }
}

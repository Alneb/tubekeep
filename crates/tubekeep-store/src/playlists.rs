//! Playlists: YouTube's (an index of `.tubekeep/playlists/*.json`) and each user's own.
//!
//! Everyone sees every YouTube playlist; a user playlist is seen and changed by its owner only. Callers pass
//! the asking user: a playlist that is not theirs answers as if it did not exist.

use crate::{ROW_SELECT, Store, StoreError, VideoRow};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::collections::HashMap;
use tubekeep_core::{Playlist, VideoId};

pub const YOUTUBE: &str = "youtube";
pub const USER: &str = "user";

/// A playlist in a list: no items, their counts.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistRow {
    pub id: String,
    /// [`YOUTUBE`] or [`USER`].
    pub kind: String,
    pub owner: Option<String>,
    pub title: String,
    pub description: String,
    pub channel_id: Option<String>,
    pub channel_name: Option<String>,
    pub updated_at: String,
    pub items: usize,
    /// How many of the items the archive holds.
    pub held: usize,
    /// The first held video, for a picture.
    pub cover: Option<String>,
}

/// One entry, in order; `video` is `None` when the archive does not hold it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistItem {
    pub pos: usize,
    pub video_id: String,
    pub title: String,
    pub channel_name: Option<String>,
    pub video: Option<VideoRow>,
}

const ROW: &str = "SELECT p.id, p.kind, p.owner, p.title, p.description, p.channel_id, p.channel_name, p.updated_at,
        (SELECT count(*) FROM playlist_items i WHERE i.playlist_id = p.id),
        (SELECT count(*) FROM playlist_items i JOIN videos v ON v.id = i.video_id WHERE i.playlist_id = p.id),
        (SELECT i.video_id FROM playlist_items i JOIN videos v ON v.id = i.video_id WHERE i.playlist_id = p.id ORDER BY i.pos LIMIT 1)
     FROM playlists p";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PlaylistRow> {
    Ok(PlaylistRow {
        id: r.get(0)?,
        kind: r.get(1)?,
        owner: r.get(2)?,
        title: r.get(3)?,
        description: r.get(4)?,
        channel_id: r.get(5)?,
        channel_name: r.get(6)?,
        updated_at: r.get(7)?,
        items: r.get::<_, i64>(8)?.try_into().unwrap_or(0),
        held: r.get::<_, i64>(9)?.try_into().unwrap_or(0),
        cover: r.get(10)?,
    })
}

fn put_items(tx: &Transaction<'_>, id: &str, items: &[(String, String, Option<String>)]) -> Result<(), StoreError> {
    tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])?;
    let mut st = tx.prepare("INSERT INTO playlist_items (playlist_id, pos, video_id, title, channel_name) VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for (pos, (video, title, channel)) in items.iter().enumerate() {
        st.execute(params![id, i64::try_from(pos).unwrap_or(i64::MAX), video, title, channel])?;
    }
    Ok(())
}

impl Store {
    /// Indexes a YouTube playlist file (replacing what the index had for it).
    pub fn playlist_put_youtube(&self, p: &Playlist) -> Result<(), StoreError> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO playlists (id, kind, owner, title, description, channel_id, channel_name, updated_at)
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET kind = ?2, owner = NULL, title = ?3, description = ?4, channel_id = ?5,
                 channel_name = ?6, updated_at = ?7",
            params![p.id, YOUTUBE, p.title, p.description, p.channel_id, p.channel_name, p.fetched_at],
        )?;
        let items: Vec<_> = p.entries.iter().map(|e| (e.id.clone(), e.title.clone(), e.channel_name.clone())).collect();
        put_items(&tx, &p.id, &items)?;
        tx.commit()?;
        Ok(())
    }

    /// `rebuild` for YouTube playlists: exactly the given files, user playlists untouched.
    pub fn playlists_rebuild(&self, files: &[Playlist]) -> Result<(), StoreError> {
        let ids: Vec<String> = {
            let mut st = self.db.prepare("SELECT id FROM playlists WHERE kind = ?1")?;
            st.query_map([YOUTUBE], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        for id in ids.iter().filter(|id| !files.iter().any(|p| &&p.id == id)) {
            self.db.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])?;
            self.db.execute("DELETE FROM playlists WHERE id = ?1", [id])?;
        }
        for p in files {
            self.playlist_put_youtube(p)?;
        }
        Ok(())
    }

    /// Every YouTube playlist and the user's own, own ones first, then by title.
    pub fn playlists(&self, user: &str) -> Result<Vec<PlaylistRow>, StoreError> {
        let mut st = self.db.prepare(&format!(
            "{ROW} WHERE p.kind = ?1 OR (p.kind = ?2 AND p.owner = ?3) ORDER BY p.kind = ?1, p.title COLLATE NOCASE, p.id"
        ))?;
        st.query_map(params![YOUTUBE, USER, user], row)?.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// One playlist the user may see, with its items in order.
    pub fn playlist(&self, user: &str, id: &str) -> Result<Option<(PlaylistRow, Vec<PlaylistItem>)>, StoreError> {
        let Some(p) = self.playlist_row(user, id)? else { return Ok(None) };
        let mut st =
            self.db.prepare("SELECT pos, video_id, title, channel_name FROM playlist_items WHERE playlist_id = ?1 ORDER BY pos")?;
        let raw: Vec<(i64, String, String, Option<String>)> =
            st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
        let held: HashMap<String, VideoRow> = self
            .rows(&format!("{ROW_SELECT} WHERE v.id IN (SELECT video_id FROM playlist_items WHERE playlist_id = ?1)"), [id])?
            .into_iter()
            .map(|v| (v.id.to_string(), v))
            .collect();
        let items = raw
            .into_iter()
            .map(|(pos, video_id, title, channel_name)| PlaylistItem {
                pos: usize::try_from(pos).unwrap_or(0),
                video: held.get(&video_id).cloned(),
                video_id,
                title,
                channel_name,
            })
            .collect();
        Ok(Some((p, items)))
    }

    fn playlist_row(&self, user: &str, id: &str) -> Result<Option<PlaylistRow>, StoreError> {
        self.db
            .query_row(&format!("{ROW} WHERE p.id = ?1 AND (p.kind = ?2 OR p.owner = ?3)"), params![id, YOUTUBE, user], row)
            .optional()
            .map_err(Into::into)
    }

    /// The user's own playlist, or `None` (another's, a YouTube one, or no such id).
    fn own(&self, user: &str, id: &str) -> Result<bool, StoreError> {
        Ok(self.playlist_row(user, id)?.is_some_and(|p| p.kind == USER))
    }

    /// The playlists (seen by `user`) that hold the video: `(id, title)`.
    pub fn playlists_with(&self, user: &str, video: &VideoId) -> Result<Vec<(String, String)>, StoreError> {
        let mut st = self.db.prepare(
            "SELECT DISTINCT p.id, p.title FROM playlists p JOIN playlist_items i ON i.playlist_id = p.id
             WHERE i.video_id = ?1 AND (p.kind = ?2 OR p.owner = ?3) ORDER BY p.kind = ?2, p.title COLLATE NOCASE",
        )?;
        st.query_map(params![video.as_str(), YOUTUBE, user], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// A new, empty playlist of the user's, under the id the caller chose.
    pub fn playlist_create(&self, user: &str, id: &str, title: &str, now: &str) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO playlists (id, kind, owner, title, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, USER, user, title, now],
        )?;
        Ok(())
    }

    /// Renames / re-describes the user's own playlist. False when it is not theirs.
    pub fn playlist_edit(&self, user: &str, id: &str, title: &str, description: &str, now: &str) -> Result<bool, StoreError> {
        if !self.own(user, id)? {
            return Ok(false);
        }
        self.db.execute(
            "UPDATE playlists SET title = ?2, description = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, title, description, now],
        )?;
        Ok(true)
    }

    pub fn playlist_delete(&self, user: &str, id: &str) -> Result<bool, StoreError> {
        if !self.own(user, id)? {
            return Ok(false);
        }
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])?;
        tx.execute("DELETE FROM playlists WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(true)
    }

    /// Replaces the order of the user's own playlist with `videos` (add = old list + one, remove = without
    /// it, move = reordered). Unknown videos are refused; titles come from the index. False when not theirs.
    pub fn playlist_set_items(&self, user: &str, id: &str, videos: &[VideoId], now: &str) -> Result<bool, StoreError> {
        if !self.own(user, id)? {
            return Ok(false);
        }
        let mut items = Vec::with_capacity(videos.len());
        for v in videos {
            let d = self.video(v)?.ok_or_else(|| StoreError::NoSuchVideo(v.to_string()))?;
            items.push((v.to_string(), d.row.title, Some(d.row.channel_name)));
        }
        let tx = self.db.unchecked_transaction()?;
        put_items(&tx, id, &items)?;
        tx.execute("UPDATE playlists SET updated_at = ?2 WHERE id = ?1", params![id, now])?;
        tx.commit()?;
        Ok(true)
    }

    /// Every user playlist with its items, for the state export.
    pub fn export_user_playlists(&self) -> Result<Vec<Value>, StoreError> {
        let mut st =
            self.db.prepare("SELECT id, owner, title, description, updated_at FROM playlists WHERE kind = ?1 ORDER BY owner, id")?;
        let lists: Vec<(String, String, String, String, String)> =
            st.query_map([USER], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for (id, owner, title, description, updated_at) in lists {
            let mut st = self.db.prepare("SELECT video_id, title, channel_name FROM playlist_items WHERE playlist_id = ?1 ORDER BY pos")?;
            let items: Vec<Value> = st
                .query_map([&id], |r| Ok(json!({"video": r.get::<_, String>(0)?, "title": r.get::<_, String>(1)?, "channel_name": r.get::<_, Option<String>>(2)?})))?
                .collect::<Result<_, _>>()?;
            out.push(
                json!({"id": id, "owner": owner, "title": title, "description": description, "updated_at": updated_at, "items": items}),
            );
        }
        Ok(out)
    }

    /// Restores exported user playlists that the index does not have. Returns how many came back.
    pub fn import_user_playlists(&self, rows: &[Value]) -> Result<usize, StoreError> {
        let mut n = 0;
        for r in rows {
            let f = |k: &str| r.get(k).and_then(Value::as_str);
            let (Some(id), Some(owner), Some(title), Some(at)) = (f("id"), f("owner"), f("title"), f("updated_at")) else { continue };
            let exists: bool = self.db.query_row("SELECT count(*) FROM playlists WHERE id = ?1", [id], |r| r.get::<_, i64>(0))? > 0;
            if exists {
                continue;
            }
            let items: Vec<(String, String, Option<String>)> = r
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|i| {
                    let v = i.get("video")?.as_str()?.to_owned();
                    Some((
                        v,
                        i.get("title").and_then(Value::as_str).unwrap_or("").to_owned(),
                        i.get("channel_name").and_then(Value::as_str).map(str::to_owned),
                    ))
                })
                .collect();
            let tx = self.db.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO playlists (id, kind, owner, title, description, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, USER, owner, title, f("description").unwrap_or(""), at],
            )?;
            put_items(&tx, id, &items)?;
            tx.commit()?;
            n += 1;
        }
        Ok(n)
    }
}

//! Share links (schema step 23) and what the public pages list (docs/SHARING.md). Which video may be shown is
//! decided in `tubekeep_core::sharing`; this holds the links and turns allow/deny lists into queries.

use crate::{ROW_SELECT, Store, StoreError, VideoRow};
use rusqlite::{OptionalExtension, params};
use tubekeep_core::VideoId;
use tubekeep_core::sharing::{ShareTarget, Targets};

/// One share link. The token is the link (`/s/l/<token>`): 128 random bits, unguessable.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ShareLink {
    pub token: String,
    /// `video`, `channel` or `playlist`, and its id.
    pub kind: String,
    pub target: String,
    /// What the link shows, as the person who made it saw it (a title).
    pub label: String,
    pub created_by: String,
    /// Unix seconds.
    pub created_at: i64,
    pub expires_at: Option<i64>,
    /// Pages served through it.
    pub views: u64,
}

impl ShareLink {
    pub fn target(&self) -> Option<ShareTarget> {
        ShareTarget::parse(&self.target)
    }
}

const LINK: &str = "SELECT token, kind, target, label, created_by, created_at, expires_at, views FROM share_links";

fn link(r: &rusqlite::Row<'_>) -> rusqlite::Result<ShareLink> {
    Ok(ShareLink {
        token: r.get(0)?,
        kind: r.get(1)?,
        target: r.get(2)?,
        label: r.get(3)?,
        created_by: r.get(4)?,
        created_at: r.get(5)?,
        expires_at: r.get(6)?,
        views: u64::try_from(r.get::<_, i64>(7)?).unwrap_or(0),
    })
}

/// `?n` placeholders' JSON array for a list, so a list of any length is one bound value (`json_each`).
fn json_list(v: &[String]) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

impl Store {
    pub fn share_add(&self, l: &ShareLink) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO share_links (token, kind, target, label, created_by, created_at, expires_at, views)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
            params![l.token, l.kind, l.target, l.label, l.created_by, l.created_at, l.expires_at],
        )?;
        Ok(())
    }

    /// The link, when it exists and has not expired at `now`.
    pub fn share_get(&self, token: &str, now: i64) -> Result<Option<ShareLink>, StoreError> {
        Ok(self
            .db
            .query_row(&format!("{LINK} WHERE token = ?1 AND (expires_at IS NULL OR expires_at > ?2)"), params![token, now], link)
            .optional()?)
    }

    pub fn share_links(&self) -> Result<Vec<ShareLink>, StoreError> {
        let mut st = self.db.prepare(&format!("{LINK} ORDER BY created_at DESC"))?;
        Ok(st.query_map([], link)?.collect::<Result<_, _>>()?)
    }

    pub fn share_remove(&self, token: &str) -> Result<bool, StoreError> {
        Ok(self.db.execute("DELETE FROM share_links WHERE token = ?1", [token])? > 0)
    }

    /// Counts a page served through the link.
    pub fn share_seen(&self, token: &str) -> Result<(), StoreError> {
        self.db.execute("UPDATE share_links SET views = views + 1 WHERE token = ?1", [token])?;
        Ok(())
    }

    /// Every playlist (YouTube's and anyone's own) that holds the video: what a playlist rule needs.
    pub fn playlists_holding(&self, video: &VideoId) -> Result<Vec<String>, StoreError> {
        let mut st = self.db.prepare("SELECT DISTINCT playlist_id FROM playlist_items WHERE video_id = ?1")?;
        Ok(st.query_map([video.as_str()], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    /// The videos `allow` names and `deny` does not, newest first, a page of them and how many in all. Only
    /// videos with a media file: a public page has nothing else to show.
    pub fn shared_videos(&self, allow: &Targets, deny: &Targets, offset: u32, limit: u32) -> Result<(Vec<VideoRow>, u64), StoreError> {
        if allow.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let named = |a: usize, b: usize, c: usize| {
            format!(
                "(v.id IN (SELECT value FROM json_each(?{a})) OR v.channel_id IN (SELECT value FROM json_each(?{b}))
                  OR v.id IN (SELECT video_id FROM playlist_items WHERE playlist_id IN (SELECT value FROM json_each(?{c}))))"
            )
        };
        let filter = format!("WHERE v.media_ext IS NOT NULL AND {} AND NOT {}", named(1, 2, 3), named(4, 5, 6));
        let p = [
            json_list(&allow.videos),
            json_list(&allow.channels),
            json_list(&allow.playlists),
            json_list(&deny.videos),
            json_list(&deny.channels),
            json_list(&deny.playlists),
        ];
        let total: i64 =
            self.db.query_row(&format!("SELECT count(*) FROM videos v {filter}"), rusqlite::params_from_iter(p.iter()), |r| r.get(0))?;
        let rows = self.rows(
            &format!("{ROW_SELECT} {filter} ORDER BY v.upload_date DESC, v.id LIMIT {limit} OFFSET {offset}"),
            rusqlite::params_from_iter(p.iter()),
        )?;
        Ok((rows, u64::try_from(total).unwrap_or(0)))
    }
}

impl Store {
    /// A playlist's title, whoever's it is (an administrator shares it; the public page shows only its videos).
    pub fn playlist_title_any(&self, id: &str) -> Result<Option<String>, StoreError> {
        Ok(self.db.query_row("SELECT title FROM playlists WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::entry;

    #[test]
    fn links_expire_and_lists_honour_the_deny_list() {
        let s = Store::open_in_memory().expect("store");
        s.upsert(&entry("aaaaaaaaaaa", "A", "20261201")).expect("a");
        s.upsert(&entry("bbbbbbbbbbb", "A", "20261202")).expect("b");
        let l = ShareLink {
            token: "t1".into(),
            kind: "video".into(),
            target: "aaaaaaaaaaa".into(),
            label: "A".into(),
            created_by: "root".into(),
            created_at: 100,
            expires_at: Some(200),
            views: 0,
        };
        s.share_add(&l).expect("add");
        assert!(s.share_get("t1", 150).expect("get").is_some());
        assert!(s.share_get("t1", 200).expect("get").is_none(), "expired");
        assert!(s.share_get("nope", 150).expect("get").is_none());
        s.share_seen("t1").expect("seen");
        assert_eq!(s.share_links().expect("list")[0].views, 1);
        let channel = s.list().expect("list")[0].channel_id.to_string();
        let allow = Targets { channels: vec![channel], ..Targets::default() };
        let (rows, total) = s.shared_videos(&allow, &Targets::default(), 0, 10).expect("shared");
        assert_eq!((rows.len(), total), (2, 2));
        let deny = Targets { videos: vec!["bbbbbbbbbbb".into()], ..Targets::default() };
        let (rows, total) = s.shared_videos(&allow, &deny, 0, 10).expect("shared");
        assert_eq!((rows[0].id.as_str(), total), ("aaaaaaaaaaa", 1));
        assert_eq!(s.shared_videos(&Targets::default(), &Targets::default(), 0, 10).expect("none").1, 0, "nothing allowed");
        assert!(s.share_remove("t1").expect("rm"));
    }
}

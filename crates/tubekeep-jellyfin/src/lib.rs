//! Keeps watched and resume position the same in tubekeep and Jellyfin, both ways, for each pair of users in
//! the settings (`jellyfin.users`).
//!
//! Prior art: TubeArchivist's Jellyfin plugin (TubeArchivistMetadata) does this from inside Jellyfin with two
//! tasks. Jellyfin→TA runs at Jellyfin's start for one Jellyfin user; TA→Jellyfin runs every minute for a list
//! of users and asks TA about every video, two requests each, then overwrites Jellyfin's state. Nothing is
//! remembered between runs, so with both on, a change on one side can be undone by the other's stale value.
//!
//! Here it runs from tubekeep's side, over Jellyfin's HTTP API, with no plugin:
//! * one listing of the user's items per run (pages of 1000), plus one write for each item that differs;
//! * Jellyfin's items are matched to videos by the id in the file name: `… [<id>].<ext>` (tubekeep's layout)
//!   or `<id>.<ext>` (TubeArchivist's), so it works on either library and needs no metadata provider;
//! * the state both sides last agreed on is kept per video ([`Store::jellyfin_agreed`]): a side that differs
//!   from it changed, and that change is copied to the other side. When both changed, the more recent wins.
//!   With nothing agreed yet (the first run), watched on either side stays watched.

pub mod client;

use serde::Serialize;
use tubekeep_core::{JellyfinSettings, VideoId};
use tubekeep_store::{Store, SyncState};

/// Positions closer than this count as the same (players save every few seconds).
pub const SLACK_S: f64 = 15.0;

/// One of Jellyfin's items, as listed for a user.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub path: String,
    pub state: SyncState,
    /// Unix seconds of `LastPlayedDate`, if any.
    pub last_played: Option<i64>,
}

/// What the sync needs from a Jellyfin server (the HTTP [`client::Client`], or a fake in tests).
pub trait Server {
    /// `(name, id)` of every user.
    fn users(&self) -> Result<Vec<(String, String)>, String>;
    /// The id of the library with this name.
    fn library(&self, name: &str) -> Result<Option<String>, String>;
    /// Every video-like item the user can see, in that library if given.
    fn items(&self, user_id: &str, library: Option<&str>) -> Result<Vec<Item>, String>;
    /// Sets the user's state of an item; `last_played` (RFC 3339) is when it changed in tubekeep.
    fn set(&self, user_id: &str, item_id: &str, state: SyncState, last_played: Option<&str>) -> Result<(), String>;
}

/// The video id in a media file's name: `… [<id>].<ext>` or `<id>.<ext>`.
pub fn video_id_from_path(path: &str) -> Option<VideoId> {
    let name = path.rsplit(['/', '\\']).next()?;
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    if let Some(open) = stem.rfind('[')
        && let Some(inner) = stem[open + 1..].strip_suffix(']')
        && let Ok(id) = inner.parse()
    {
        return Some(id);
    }
    stem.parse().ok()
}

/// The same state, as far as the sync cares: watched on both (the position does not matter then), or not
/// watched on both at about the same position.
pub fn same(a: SyncState, b: SyncState) -> bool {
    a.watched == b.watched && (a.watched || (a.position_s - b.position_s).abs() <= SLACK_S)
}

/// The state both sides should have. `tk_newer`: tubekeep's state changed after Jellyfin's.
pub fn decide(tk: SyncState, jf: SyncState, agreed: Option<SyncState>, tk_newer: bool) -> SyncState {
    if same(tk, jf) {
        return tk;
    }
    let newer = if tk_newer { tk } else { jf };
    match agreed {
        Some(a) => match (!same(tk, a), !same(jf, a)) {
            (true, false) => tk,
            (false, true) => jf,
            _ => newer,
        },
        // First meeting: watched anywhere stays watched; otherwise the more recent position.
        None if tk.watched != jf.watched => SyncState { watched: true, position_s: if tk.watched { tk.position_s } else { jf.position_s } },
        None => newer,
    }
}

const UNWATCHED: SyncState = SyncState { watched: false, position_s: 0.0 };

/// What one pair's sync did (or, in a dry run, would do).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PairReport {
    pub tubekeep: String,
    pub jellyfin: String,
    /// Jellyfin's items seen.
    pub items: usize,
    /// Of those, the ones that are videos in this library.
    pub matched: usize,
    /// Changes copied into tubekeep.
    pub to_tubekeep: Vec<String>,
    /// Changes copied into Jellyfin.
    pub to_jellyfin: Vec<String>,
    /// Writes that failed (they are tried again next time).
    pub failed: Vec<String>,
    /// The pair could not be synced at all.
    pub error: Option<String>,
}

fn unix(rfc3339: &str) -> Option<i64> {
    rfc3339.parse::<jiff::Timestamp>().ok().map(|t| t.as_second())
}

/// Syncs every pair in the settings. `dry_run`: reads both sides and reports, writes nothing. `now` is
/// RFC 3339, stamped on what is written into tubekeep.
pub fn sync(server: &dyn Server, store: &Store, settings: &JellyfinSettings, dry_run: bool, now: &str) -> Result<Vec<PairReport>, String> {
    let users = server.users()?;
    let library = match settings.library.trim() {
        "" => None,
        name => Some(server.library(name)?.ok_or_else(|| format!("Jellyfin has no library named {name:?}"))?),
    };
    let videos = store.video_id_set().map_err(|e| e.to_string())?;
    let mut reports = Vec::new();
    for pair in &settings.users {
        let mut r = PairReport { tubekeep: pair.tubekeep.clone(), jellyfin: pair.jellyfin.clone(), ..PairReport::default() };
        match users.iter().find(|(name, _)| name.eq_ignore_ascii_case(&pair.jellyfin)) {
            None => r.error = Some(format!("Jellyfin has no user {:?}", pair.jellyfin)),
            Some((_, jf_id)) => {
                if let Err(e) = sync_pair(server, store, &videos, jf_id, library.as_deref(), dry_run, now, &mut r) {
                    r.error = Some(e);
                }
            }
        }
        reports.push(r);
    }
    Ok(reports)
}

#[allow(clippy::too_many_arguments)]
fn sync_pair(
    server: &dyn Server,
    store: &Store,
    videos: &std::collections::HashSet<String>,
    jf_id: &str,
    library: Option<&str>,
    dry_run: bool,
    now: &str,
    r: &mut PairReport,
) -> Result<(), String> {
    let items = server.items(jf_id, library)?;
    r.items = items.len();
    let tk_states = store.user_states(&r.tubekeep).map_err(|e| e.to_string())?;
    let agreed = store.jellyfin_agreed(&r.tubekeep, &r.jellyfin).map_err(|e| e.to_string())?;
    let mut seen = std::collections::HashSet::new();
    let mut agree = Vec::new();
    for item in &items {
        let Some(id) = video_id_from_path(&item.path) else { continue };
        if !videos.contains(id.as_str()) || !seen.insert(id.to_string()) {
            continue; // not a video of this library, or a second copy of one already done
        }
        r.matched += 1;
        let (tk, tk_at) = match tk_states.get(id.as_str()) {
            Some((s, at)) => (*s, Some(at.as_str())),
            None => (UNWATCHED, None),
        };
        let jf = item.state;
        // An agreement made with another item (the library moved, the item was added again) says nothing about
        // this one: its played state starts empty, which is no decision to unwatch.
        let last = agreed.get(id.as_str()).filter(|(_, agreed_item)| *agreed_item == item.id).map(|(s, _)| *s);
        let tk_newer = match (tk_at.and_then(unix), item.last_played) {
            (Some(t), Some(j)) => t >= j,
            (Some(_), None) => true,
            (None, _) => false,
        };
        let target = decide(tk, jf, last, tk_newer);
        let mut ok = true;
        if !same(tk, target) {
            r.to_tubekeep.push(id.to_string());
            if !dry_run && let Err(e) = store.put_user_state(&r.tubekeep, &id, target, now) {
                r.failed.push(format!("{id} (tubekeep): {e}"));
                ok = false;
            }
        }
        if !same(jf, target) {
            r.to_jellyfin.push(id.to_string());
            if !dry_run && let Err(e) = server.set(jf_id, &item.id, target, if same(tk, target) { tk_at } else { Some(now) }) {
                r.failed.push(format!("{id} (Jellyfin): {e}"));
                ok = false;
            }
        }
        let worth_keeping = last.is_some_and(|l| !same(l, target)) || (last.is_none() && !same(target, UNWATCHED));
        if ok && worth_keeping {
            agree.push((id.to_string(), item.id.clone(), target));
        }
    }
    if !dry_run {
        store.jellyfin_agree(&r.tubekeep, &r.jellyfin, &agree).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;

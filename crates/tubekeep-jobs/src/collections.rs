//! Channels and YouTube playlists looked at again, like TA's channel and playlist reindex: a channel's name,
//! description and pictures, a playlist's entries, title and description. Each is due once per refresh interval
//! (90 days), never-checked ones first; a day's share is the same as for videos, so a large library spreads out.
//! One flat listing each: the first entry of a channel's videos tab (it carries the channel's own data), a
//! playlist in full. Subscribed playlists are left to the scan, which reads them far more often.

use crate::control::{Jitter, Stop};
use crate::refresh::slice_size;
use crate::{Config, JobError, RunEnd, Sources, unix_now};
use tubekeep_core::YtChannelId;
use tubekeep_files::{ChannelArt, Library};
use tubekeep_store::Store;
use tubekeep_ytdlp::{Retry, YtError};

/// What one pass did; `notes` are for the log.
#[derive(Debug, Default)]
pub struct CollectionsReport {
    pub channels: usize,
    pub playlists: usize,
    pub notes: Vec<String>,
}

/// The `meta` key holding when a channel was last looked at (unix seconds).
fn checked_key(id: &YtChannelId) -> String {
    format!("channel_checked:{id}")
}

/// The same for a playlist YouTube did not answer for (one that did answer has its file's `fetched_at`).
fn playlist_checked_key(id: &str) -> String {
    format!("playlist_checked:{id}")
}

enum Due {
    Channel(YtChannelId, String),
    Playlist(String),
}

/// Looks at the channels and playlists due at `now`. A bot wall or a throttle ends the pass like it ends a refresh.
pub fn refresh_collections(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    config: &Config,
    stop: &Stop,
) -> Result<(RunEnd, CollectionsReport), JobError> {
    let now = unix_now();
    let interval = i64::from(config.refresh.interval_days) * 86_400;
    let mut report = CollectionsReport::default();

    // Channels: (last check, id, folder), oldest first, never-checked (0) before all.
    let mut channels = Vec::new();
    let known = store.find_channels(&[], 0, usize::MAX)?;
    let total_channels = known.total;
    for c in known.items {
        let Some(id) = c.id.youtube() else { continue };
        let at: i64 = store.meta_get(&checked_key(&id))?.and_then(|v| v.parse().ok()).unwrap_or(0);
        if now - at >= interval
            && let Some(dir) = store.channel_dir(&id)?
        {
            channels.push((at, id, dir));
        }
    }
    channels.sort_by_key(|(at, ..)| *at);
    channels.truncate(slice_size(total_channels, config.refresh.interval_days));

    let mut playlists = Vec::new();
    let all = library.load_playlists().map(|(all, _)| all).unwrap_or_else(|e| {
        report.notes.push(format!("playlists not read: {e}"));
        Vec::new()
    });
    let total_playlists = all.len();
    for p in all {
        let failed: i64 = store.meta_get(&playlist_checked_key(&p.id))?.and_then(|v| v.parse().ok()).unwrap_or(0);
        let at = chrono_like_seconds(&p.fetched_at).unwrap_or(0).max(failed);
        if now - at >= interval && !store.is_subscribed(&p.id)? {
            playlists.push((at, p.id));
        }
    }
    playlists.sort_by_key(|(at, _)| *at);
    playlists.truncate(slice_size(total_playlists, config.refresh.interval_days));

    let due: Vec<Due> = channels
        .into_iter()
        .map(|(_, id, dir)| Due::Channel(id, dir))
        .chain(playlists.into_iter().map(|(_, id)| Due::Playlist(id)))
        .collect();
    let mut jitter = Jitter::from_clock();
    for (i, item) in due.iter().enumerate() {
        if i > 0 && stop.sleep(jitter.pause(config.pause)) || stop.requested() {
            return Ok((RunEnd::Stopped, report));
        }
        let result = match item {
            Due::Channel(id, dir) => channel(store, library, sources, id, dir, now, &mut report),
            Due::Playlist(id) => playlist(store, library, sources, id, &mut report),
        };
        if let Err(e) = result {
            match e.retry() {
                Retry::FixSetup => return Ok((RunEnd::NeedsFix { message: e.to_string() }, report)),
                Retry::Backoff(d) | Retry::Offline(d) => {
                    // From this answer, not from the start of a pass that may have taken longer than the wait.
                    let until = unix_now() + i64::try_from(d.as_secs()).unwrap_or(0);
                    return Ok((RunEnd::BackOff { until, message: e.to_string() }, report));
                }
                // This one only (gone, renamed beyond recognition, an unknown answer): it had its turn, and is looked
                // at again after the interval. Left unmarked it would stay the oldest and take a place of every
                // night's share, for a small library the only one.
                _ => {
                    report.notes.push(format!("{}: {e}", item.name()));
                    store.meta_set(&item.checked_key(), &now.to_string())?;
                }
            }
        }
    }
    Ok((RunEnd::Drained, report))
}

impl Due {
    fn checked_key(&self) -> String {
        match self {
            Due::Channel(id, _) => checked_key(id),
            Due::Playlist(id) => playlist_checked_key(id),
        }
    }

    fn name(&self) -> String {
        match self {
            Due::Channel(id, dir) => format!("channel {dir} ({id})"),
            Due::Playlist(id) => format!("playlist {id}"),
        }
    }
}

fn channel(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    id: &YtChannelId,
    dir: &str,
    now: i64,
    report: &mut CollectionsReport,
) -> Result<(), YtError> {
    let listing = sources.list(&format!("{}/videos", tubekeep_ytdlp::channel_url(id)), Some(1))?;
    let mut changed = Vec::new();
    if let Some(name) = listing.channel.as_deref().filter(|n| !n.is_empty()) {
        match library.update_channel_nfo(dir, id, name, listing.description.as_deref().unwrap_or("")) {
            Ok(true) => changed.push("name and description"),
            Ok(false) => {}
            Err(e) => report.notes.push(format!("channel {dir}: tvshow.nfo: {e}")),
        }
    }
    for (art, url) in [(ChannelArt::Poster, &listing.avatar_url), (ChannelArt::Banner, &listing.banner_url)] {
        let Some(url) = url else { continue };
        match sources.thumbnail(url) {
            Ok(Some(bytes)) => match library.update_channel_art(dir, art, &bytes) {
                Ok(true) => changed.push(art.file()),
                Ok(false) => {}
                Err(e) => report.notes.push(format!("channel {dir}: {}: {e}", art.file())),
            },
            Ok(None) => {}
            Err(e) => report.notes.push(format!("channel {dir}: {}: {e}", art.file())),
        }
    }
    if !changed.is_empty() {
        report.notes.push(format!("channel {dir}: new {}", changed.join(", ")));
    }
    let _ = store.meta_set(&checked_key(id), &now.to_string());
    report.channels += 1;
    Ok(())
}

fn playlist(store: &Store, library: &Library, sources: &dyn Sources, id: &str, report: &mut CollectionsReport) -> Result<(), YtError> {
    let listing = sources.list(&crate::playlist_url(id), None)?;
    if listing.entries.is_empty() {
        // An empty answer never empties what is kept (a playlist gone private answers like this too).
        report.notes.push(format!("playlist {id}: YouTube listed no entries; the kept list stays"));
        let _ = store.meta_set(&playlist_checked_key(id), &unix_now().to_string());
        return Ok(());
    }
    crate::scan::keep_playlist(library, store, id, &listing, false).map_err(YtError::Io)?;
    report.playlists += 1;
    Ok(())
}

/// RFC 3339 (`2026-12-19T01:02:03Z`, as `now_rfc3339` writes it) → unix seconds; `None` when unreadable.
fn chrono_like_seconds(t: &str) -> Option<i64> {
    let (date, time) = t.split_once('T')?;
    let day = crate::refresh::day_start(date)?;
    let hms: Vec<i64> = time.get(..8)?.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    Some(day + hms.first()? * 3600 + hms.get(1)? * 60 + hms.get(2)?)
}

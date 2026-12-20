//! Subscriptions: finding what a subscribed channel or playlist has that the library does not, and queueing it.
//!
//! Modelled on TubeArchivist's scan (`download/src/subscriptions.py`, `download/src/queue.py`,
//! `channel/src/remote_query.py`), read 2026-12-18:
//!
//! - each subscribed channel's tabs are listed with a **flat** extraction capped per tab
//!   (`https://www.youtube.com/channel/<id>/videos|shorts|streams`, `playlist_items :N`), each playlist likewise;
//! - between two listings TA sleeps `sleep_interval` × [0.5, 1.5) (`rand_sleep`): here the runner's own pause;
//! - what is indexed, queued or ignored is skipped (TA's `to_skip`), so a scan never re-adds a video the user
//!   deleted and ignored;
//! - a bot wall aborts the whole task (TA raises `ConnectionError`), so do a throttle and a lost network here.
//!
//! Differences, on purpose: TA opens each new video (one more request per video, plus its thumbnail) unless
//! `extract_flat` is set; tubekeep queues straight from the flat entry, because the runner opens the video
//! anyway when it downloads it. Upcoming and live entries are left for a later scan instead of being queued
//! to wait. A channel that has no such tab is not an error.

use crate::control::{Jitter, Stop};
use crate::{Event, JobError, RunEnd, Sources, unix_now};
use std::time::Duration;
use tubekeep_core::{ChannelId, Playlist, PlaylistEntry, SubscriptionSettings, Tab, Target};
use tubekeep_files::{Library, now_rfc3339};
use tubekeep_store::{Added, QueueItem, Store, SubKind, Subscription};
use tubekeep_ytdlp::{Listing, Retry, YtError};

/// The URL a scan lists for a channel tab.
pub fn tab_url(channel: &ChannelId, tab: Tab) -> String {
    format!("https://www.youtube.com/channel/{channel}/{}", tab.path())
}

pub fn playlist_url(id: &str) -> String {
    format!("https://www.youtube.com/playlist?list={id}")
}

/// What one subscription's scan found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Entries listed.
    pub listed: usize,
    /// New videos queued.
    pub added: u32,
    /// The name YouTube gives now (channels get renamed).
    pub name: Option<String>,
}

/// Scans the active subscriptions (or only `only`, active or not), queueing what is new. Returns how the run
/// ended and how many videos were queued in all.
#[allow(clippy::too_many_arguments)]
pub fn scan(
    store: &Store,
    lib: &Library,
    sources: &dyn Sources,
    settings: &SubscriptionSettings,
    pause: Duration,
    stop: &Stop,
    only: &[String],
    emit: &mut dyn FnMut(Event),
) -> Result<(RunEnd, u32), JobError> {
    let subs: Vec<Subscription> =
        store.sub_list()?.into_iter().filter(|s| if only.is_empty() { s.active } else { only.contains(&s.id) }).collect();
    emit(Event::ScanStarted { subscriptions: subs.len() });
    let mut jitter = Jitter::from_clock();
    let mut first = true;
    let (mut total, mut failed) = (0_u32, 0_usize);
    let mut pace = |stop: &Stop, emit: &mut dyn FnMut(Event)| {
        if !std::mem::take(&mut first) {
            let p = jitter.pause(pause);
            emit(Event::Pause { seconds: p.as_secs_f64() });
            return stop.sleep(p);
        }
        stop.requested()
    };
    let end = 'subs: {
        for sub in &subs {
            match scan_one(store, lib, sources, settings, sub, stop, &mut pace, emit)? {
                Ok(found) => {
                    total += found.added;
                    store.sub_scanned(&sub.id, unix_now(), found.added, None, found.name.as_deref())?;
                    emit(Event::Scanned {
                        id: sub.id.clone(),
                        name: found.name.unwrap_or_else(|| sub.name.clone()),
                        listed: found.listed,
                        added: found.added,
                        error: None,
                    });
                }
                Err(Stop2::End(end)) => break 'subs end,
                Err(Stop2::Failed(e, found)) => {
                    // This subscription only (gone, renamed beyond recognition, an unknown answer): the scan goes on.
                    failed += 1;
                    total += found.added;
                    store.sub_scanned(&sub.id, unix_now(), found.added, Some(&e), found.name.as_deref())?;
                    emit(Event::Scanned {
                        id: sub.id.clone(),
                        name: sub.name.clone(),
                        listed: found.listed,
                        added: found.added,
                        error: Some(e),
                    });
                }
            }
        }
        RunEnd::Drained
    };
    emit(Event::RunFinished { end: end.clone(), done: total as usize, failed, waiting: 0 });
    Ok((end, total))
}

/// Why one subscription's scan did not finish.
enum Stop2 {
    /// The whole scan ends (stop button, bot wall, throttle, offline).
    End(RunEnd),
    /// This subscription failed; what was queued before the failure stays queued.
    Failed(String, Found),
}

type Pace<'a> = dyn FnMut(&Stop, &mut dyn FnMut(Event)) -> bool + 'a;

#[allow(clippy::too_many_arguments)]
fn scan_one(
    store: &Store,
    lib: &Library,
    sources: &dyn Sources,
    settings: &SubscriptionSettings,
    sub: &Subscription,
    stop: &Stop,
    pace: &mut Pace<'_>,
    emit: &mut dyn FnMut(Event),
) -> Result<Result<Found, Stop2>, JobError> {
    // A new subscription follows what comes out from now on: its first scan only notes what is there. A
    // backfill (asked from the channel page) queues everything once, older videos too, whatever the sizes say.
    let backfill = store.sub_backfill(&sub.id)?;
    let mode = if backfill {
        Mode::Everything
    } else if sub.scanned_at.is_none() {
        Mode::NoteOnly
    } else {
        Mode::New
    };
    let mut lists: Vec<(String, Option<u32>)> = Vec::new();
    match sub.kind {
        SubKind::Channel => {
            let Ok(channel) = sub.id.parse::<ChannelId>() else {
                return Ok(Err(Stop2::Failed(format!("{} is not a channel id", sub.id), Found::default())));
            };
            for tab in Tab::ALL {
                let limit = settings.tab(&sub.limits, tab);
                if limit != tubekeep_core::Limit::Off {
                    lists.push((tab_url(&channel, tab), if backfill { None } else { limit.cap() }));
                }
            }
        }
        SubKind::Playlist => {
            let limit = settings.playlist(&sub.limits);
            if limit != tubekeep_core::Limit::Off {
                lists.push((playlist_url(&sub.id), if backfill { None } else { limit.cap() }));
            }
        }
    }
    let mut found = Found::default();
    for (url, cap) in lists {
        if pace(stop, emit) {
            return Ok(Err(Stop2::End(RunEnd::Stopped)));
        }
        // A routine scan asks for YouTube's first page only: everything older was seen by earlier scans, so the
        // rest of the cap would be thousands of requests to learn nothing (600 channels × 2 tabs × ~17 pages for a
        // cap of 500, every scan). Only when that page is all new (more came out since the last scan than one
        // page holds) is the listing asked again to the full cap.
        let shallow = (mode == Mode::New).then_some(FIRST_PAGE).filter(|f| cap.is_none_or(|c| c > *f));
        let mut listing = match sources.list(&url, shallow.or(cap)) {
            Ok(l) => l,
            Err(e) => return Ok(Err(stop_or_fail(e, found))),
        };
        if let Some(f) = shallow
            && listing.entries.len() >= f as usize
            && !any_seen(store, sub, &listing)?
        {
            if pace(stop, emit) {
                return Ok(Err(Stop2::End(RunEnd::Stopped)));
            }
            listing = match sources.list(&url, cap) {
                Ok(l) => l,
                Err(e) => return Ok(Err(stop_or_fail(e, found))),
            };
        }
        if found.name.is_none() {
            found.name = match sub.kind {
                SubKind::Channel => listing.channel.clone(),
                SubKind::Playlist => Some(listing.title.clone()),
            };
        }
        found.listed += listing.entries.len();
        // A channel already in the library without its pictures gets them from this listing: no extra request.
        if let (SubKind::Channel, Ok(channel)) = (&sub.kind, sub.id.parse::<ChannelId>())
            && let Ok(Some(dir)) = store.channel_dir(&channel)
        {
            for text in crate::channel_pictures(lib, sources, &dir, &listing) {
                tubekeep_core::problems::report("scan", format!("{}: {text}", sub.name), vec![]);
            }
        }
        found.added += queue_new(store, sub, &listing, mode)?;
        if sub.kind == SubKind::Playlist
            && let Err(e) = keep_playlist(lib, store, &sub.id, &listing, cap.is_some())
        {
            return Ok(Err(Stop2::Failed(format!("writing the playlist file: {e}"), found)));
        }
    }
    if backfill {
        store.sub_set_backfill(&sub.id, false)?;
    }
    Ok(Ok(found))
}

/// How many entries one request of a channel tab brings (YouTube's page is 30; a playlist's is 100): a routine scan
/// asks for this many first.
pub const FIRST_PAGE: u32 = 30;

/// Whether a scan saw any of the listing's entries before (an upcoming one does not count: it is noted only once
/// it is out).
fn any_seen(store: &Store, sub: &Subscription, listing: &Listing) -> Result<bool, JobError> {
    for e in listing.entries.iter().filter(|e| !e.not_yet) {
        if store.sub_seen(&sub.id, e.id.as_str())? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What a scan does with the videos it lists.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// The first scan of a subscription: note them, queue nothing (they came out before subscribing).
    NoteOnly,
    /// Queue the ones not seen before.
    New,
    /// Queue all of them (a backfill).
    Everything,
}

/// Writes a scanned playlist's file and indexes it. A capped listing saw only the first entries: the ones the
/// previous file had beyond them are kept after them, so a small scan size never shortens the playlist.
pub(crate) fn keep_playlist(lib: &Library, store: &Store, id: &str, listing: &Listing, capped: bool) -> Result<(), String> {
    let mut entries: Vec<PlaylistEntry> =
        listing.entries.iter().map(|e| PlaylistEntry { id: e.id.to_string(), title: e.title.clone(), channel_name: None }).collect();
    let old = lib.load_playlists().map_err(|e| e.to_string())?.0.into_iter().find(|p| p.id == id);
    if capped && let Some(old) = &old {
        for e in &old.entries {
            if !entries.iter().any(|n| n.id == e.id) {
                entries.push(e.clone());
            }
        }
    }
    let p = Playlist {
        id: id.to_owned(),
        title: if listing.title.is_empty() {
            old.as_ref().map_or_else(|| id.to_owned(), |o| o.title.clone())
        } else {
            listing.title.clone()
        },
        channel_id: listing.channel_id.as_ref().map(ToString::to_string).or_else(|| old.as_ref().and_then(|o| o.channel_id.clone())),
        channel_name: listing.channel.clone().or_else(|| old.as_ref().and_then(|o| o.channel_name.clone())),
        description: listing.description.clone().or_else(|| old.as_ref().map(|o| o.description.clone())).unwrap_or_default(),
        entries,
        fetched_at: now_rfc3339(),
        source: "youtube".into(),
    };
    lib.save_playlist(&p).map_err(|e| e.to_string())?;
    store.playlist_put_youtube(&p).map_err(|e| e.to_string())
}

/// Queues a listing's new entries (as `mode` says); returns how many. Every listed entry is noted as seen.
fn queue_new(store: &Store, sub: &Subscription, listing: &Listing, mode: Mode) -> Result<u32, JobError> {
    let channel = listing.channel.clone().unwrap_or_else(|| sub.name.clone());
    let mut added = 0;
    for e in &listing.entries {
        if e.not_yet {
            continue; // an upcoming premiere: new once it is out, so not noted yet
        }
        let seen = store.sub_seen(&sub.id, e.id.as_str())?;
        store.sub_see(&sub.id, &[e.id.as_str()])?;
        let wanted = match mode {
            Mode::NoteOnly => false,
            Mode::New => !seen,
            Mode::Everything => true,
        };
        if !wanted || e.unavailable || store.known(&e.id)? {
            continue;
        }
        let mut item = QueueItem::pending(e.id.clone(), sub.keep, false, now_rfc3339(), sub.added_by.clone());
        item.title.clone_from(&e.title);
        item.channel_name.clone_from(&channel);
        item.audio_only = sub.limits.audio_only;
        if store.queue_add(&item)? == Added::Queued {
            store.queue_from(&item.id, &sub.id)?;
            added += 1;
        }
    }
    Ok(added)
}

fn stop_or_fail(e: YtError, found: Found) -> Stop2 {
    let now = unix_now();
    let at = |d: Duration| now + i64::try_from(d.as_secs()).unwrap_or(0);
    match e.retry() {
        _ if matches!(e, YtError::Cancelled) => Stop2::End(RunEnd::Stopped),
        Retry::FixSetup => Stop2::End(RunEnd::NeedsFix { message: e.to_string() }),
        Retry::Backoff(d) | Retry::Offline(d) => Stop2::End(RunEnd::BackOff { until: at(d), message: e.to_string() }),
        Retry::Never | Retry::FixVideo | Retry::After(_) => Stop2::Failed(e.to_string(), found),
    }
}

/// What a subscribe request points at, resolved to an id and a name with one request (a video → its channel,
/// as TA does; a handle → its channel id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub kind: SubKind,
    pub id: String,
    pub name: String,
}

pub fn resolve(sources: &dyn Sources, target: &Target) -> Result<Resolved, String> {
    let channel_of = |l: Listing, asked: &str| match l.channel_id {
        Some(id) => Ok(Resolved { kind: SubKind::Channel, name: l.channel.unwrap_or_else(|| id.to_string()), id: id.to_string() }),
        None => Err(format!("YouTube did not say which channel {asked} is")),
    };
    match target {
        Target::Channel(c) => {
            let l = sources.list(&tab_url(c, Tab::Videos), Some(1)).map_err(|e| e.to_string())?;
            // A channel without a videos tab answers with an empty listing: the id is still right.
            Ok(Resolved { kind: SubKind::Channel, id: c.to_string(), name: l.channel.unwrap_or_else(|| c.to_string()) })
        }
        Target::Handle(h) => {
            let l = sources.list(&format!("https://www.youtube.com/@{h}"), Some(1)).map_err(|e| e.to_string())?;
            channel_of(l, &format!("@{h}"))
        }
        Target::Video(v) => {
            let p = sources.probe(v, None).map_err(|e| e.to_string())?;
            Ok(Resolved { kind: SubKind::Channel, id: p.info.channel_id.to_string(), name: p.info.channel_name })
        }
        Target::Playlist(p) => {
            let l = sources.list(&playlist_url(p.as_str()), Some(1)).map_err(|e| e.to_string())?;
            Ok(Resolved { kind: SubKind::Playlist, id: p.to_string(), name: if l.title.is_empty() { p.to_string() } else { l.title } })
        }
    }
}

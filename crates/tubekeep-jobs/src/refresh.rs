//! Refresh: look at videos already in the library again, record what YouTube changed (docs/REFRESH.md).
//!
//! - [`due`] picks the videos (pure, tested without a clock): second looks at unconfirmed "gone" answers,
//!   then the ladder (+1 d, +7 d, +30 d after publication), then a daily slice of the least recently
//!   checked, sized like TA's `(n / interval_days + 1) · 1.2`.
//! - [`refresh`] walks them one at a time with the download runner's pause (TA's `rand_sleep`: 10 s ± 50 %),
//!   so a refresh is never a burst. A bot wall or a rate limit ends the run at once, like a download.
//! - The costly extras are rationed per run, youngest videos first (the ladder comes before the slice): at most
//!   [`CommentLimits::deep_per_night`] deeper comment passes and [`Schedule::subtitles_per_night`] subtitle
//!   fetches. Whatever is left over waits for the next nights; a run is never a burst of comment pages.
//! - **Subtitles are fetched again**, not only the missing ones: YouTube edits them (auto captions are
//!   regenerated, people fix their tracks, most of it while a video is young). A track that changed replaces the
//!   stored one, whose old version is kept (`<stem>.was-<stamp>.<label>.<ext>.zst`, named in the history).
//!
//! **"Gone" is never decided on one answer.** TA marks a video inactive on any failed extract, so a
//! throttled night empties the "active" list. Here a gone answer is only a [`Suspect`]; it becomes history
//! when a second look at least [`Schedule::recheck`] later says the same.

use crate::control::{Jitter, Stop};
use crate::{Config, Event, JobError, RunEnd, Sources, community, unix_now};
use std::time::Duration;
use tubekeep_core::CommentLimits;
use tubekeep_core::{Availability, VideoId};
use tubekeep_files::Entry;
use tubekeep_files::{Fresh, Library, now_rfc3339};
use tubekeep_store::{RefreshCandidate, Store, Suspect};
use tubekeep_ytdlp::{CommentPass, CookieReason, DownloadPlan, Retry, YtError};

const DAY: i64 = 86_400;

/// When videos are looked at again.
#[derive(Debug, Clone)]
pub struct Schedule {
    /// Days after publication at which a video is checked once each (early edits happen early).
    pub ladder_days: Vec<u32>,
    /// After the ladder, a video is due again once its last check is this old (TA's default: 90).
    pub interval_days: u32,
    /// How long an unconfirmed "gone" waits for its second look.
    pub recheck: Duration,
    /// A video the index holds as gone is looked at again once its last check is this old: two answers a day
    /// apart can both be wrong (an outage, a region block, TA's import), and a video that comes back is believed.
    pub gone_days: u32,
    /// At most this many videos per run get their subtitles fetched again (each wanted track is one request,
    /// 2 s apart). The ladder comes first, so young videos, whose tracks change most, are never left out; the
    /// default covers the daily slice of a library of ~4,500 videos, so every video's tracks are looked at again
    /// once per `interval_days`.
    pub subtitles_per_night: usize,
}

impl Default for Schedule {
    fn default() -> Schedule {
        Schedule {
            ladder_days: vec![1, 7, 30],
            interval_days: 90,
            recheck: Duration::from_secs(20 * 3600),
            gone_days: 7,
            subtitles_per_night: 60,
        }
    }
}

/// Is the deeper comment pass due for `entry` at `now`? Once per video, at the first refresh at least
/// `deep_after_days` after publication (or after the download, when the upload date is unknown). A video
/// imported from TA only when [`CommentLimits::deep_imported`] says so.
pub fn deep_comments_due(entry: &Entry, limits: &CommentLimits, now: i64) -> bool {
    if limits.max == 0 || limits.deep_max == 0 || entry.state.comments_deep_at.is_some() || entry.info.live_now {
        return false;
    }
    if entry.imported_from.is_some() && !limits.deep_imported {
        return false;
    }
    let since = entry
        .info
        .upload_date
        .as_deref()
        .and_then(day_start)
        .or_else(|| entry.state.added_at.parse::<jiff::Timestamp>().ok().map(|t| t.as_second()));
    since.is_some_and(|t| now >= t + i64::from(limits.deep_after_days) * DAY)
}

/// Why a video is due (shown in the log, so the schedule is never a mystery).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum Reason {
    /// The second look at an unconfirmed "gone".
    Recheck,
    /// The ladder step `days` after publication.
    Ladder { days: u32 },
    /// The daily slice of the least recently checked.
    Oldest,
    /// The weekly look at a video held as gone: is it still?
    StillGone,
}

/// The videos due at `now`, in the order they should run: rechecks, the gone, ladder steps, then the oldest slice.
pub fn due(candidates: &[RefreshCandidate], now: i64, s: &Schedule) -> Vec<(VideoId, Reason)> {
    let recheck = i64::try_from(s.recheck.as_secs()).unwrap_or(i64::MAX / 2);
    let mut rechecks = Vec::new();
    let mut gone = Vec::new();
    let mut ladder = Vec::new();
    let mut oldest: Vec<(i64, &VideoId)> = Vec::new();
    for c in candidates {
        if let Some(sus) = c.suspect {
            if now >= sus.since + recheck {
                rechecks.push((c.id.clone(), Reason::Recheck));
            }
            continue; // waiting for its own timer, whatever else is due
        }
        let added = c.added_at.parse::<jiff::Timestamp>().map(|t| t.as_second()).unwrap_or(0);
        let last = c.checked_at.unwrap_or(added);
        if c.availability.is_gone() {
            if now - last >= i64::from(s.gone_days) * DAY {
                gone.push((c.id.clone(), Reason::StillGone));
            }
            continue; // no ladder or slice: the weekly look covers it
        }
        let published = c.upload_date.as_deref().and_then(day_start);
        // The newest ladder step that is reached and not yet covered by a check.
        let step = published.and_then(|p| {
            s.ladder_days.iter().rev().copied().find(|d| {
                let at = p + i64::from(*d) * DAY;
                now >= at && last < at
            })
        });
        match step {
            Some(days) => ladder.push((c.id.clone(), Reason::Ladder { days })),
            None if now - last >= i64::from(s.interval_days) * DAY => oldest.push((last, &c.id)),
            None => {}
        }
    }
    oldest.sort();
    let slice = slice_size(candidates.len(), s.interval_days);
    rechecks
        .into_iter()
        .chain(gone)
        .chain(ladder)
        .chain(oldest.into_iter().take(slice).map(|(_, id)| (id.clone(), Reason::Oldest)))
        .collect()
}

/// TA's daily share: enough that every video comes round once per interval, plus 20 %.
pub(crate) fn slice_size(total: usize, interval_days: u32) -> usize {
    (total / interval_days.max(1) as usize + 1) * 6 / 5
}

/// `YYYY-MM-DD` → unix seconds at 00:00 UTC.
pub(crate) fn day_start(date: &str) -> Option<i64> {
    let d: jiff::civil::Date = date.parse().ok()?;
    d.to_zoned(jiff::tz::TimeZone::UTC).ok().map(|z| z.timestamp().as_second())
}

/// What one refresh decided.
/// What is left of a run's ration of costly extras.
struct Budget {
    deep: u32,
    subtitles: usize,
}

enum Outcome {
    Done,
    Skipped,
    Waiting,
    End(RunEnd),
}

/// Refreshes `ids` in order. The caller holds the [`RunLock`](crate::RunLock): refreshes and downloads
/// share one yt-dlp at a time per library, which is what keeps YouTube calm.
pub fn refresh(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    config: &Config,
    stop: &Stop,
    ids: &[VideoId],
    emit: &mut dyn FnMut(Event),
) -> Result<RunEnd, JobError> {
    let mut jitter = Jitter::from_clock();
    let (mut done, mut failed, mut waiting) = (0, 0, 0);
    emit(Event::RunStarted { pending: ids.len() });
    let mut end = RunEnd::Drained;
    let mut budget = Budget { deep: config.settings.comments.deep_per_night, subtitles: config.refresh.subtitles_per_night };
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            let pause = jitter.pause(config.pause);
            emit(Event::Pause { seconds: pause.as_secs_f64() });
            if stop.sleep(pause) {
                end = RunEnd::Stopped;
                break;
            }
        }
        if stop.requested() {
            end = RunEnd::Stopped;
            break;
        }
        match one(store, library, sources, config, id, &mut budget, emit)? {
            Outcome::Done => done += 1,
            Outcome::Skipped => failed += 1,
            Outcome::Waiting => waiting += 1,
            Outcome::End(e) => {
                end = e;
                break;
            }
        }
    }
    emit(Event::RunFinished { end: end.clone(), done, failed, waiting });
    Ok(end)
}

fn one(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    config: &Config,
    id: &VideoId,
    budget: &mut Budget,
    emit: &mut dyn FnMut(Event),
) -> Result<Outcome, JobError> {
    let skip = |emit: &mut dyn FnMut(Event), error: String| {
        emit(Event::Skipped { id: id.clone(), error });
        Ok(Outcome::Skipped)
    };
    let Some((dir, stem)) = store.location(id)? else {
        return skip(emit, "not in the index (run `tubekeep rebuild`?)".into());
    };
    let entry = match library.read_one(&dir, &stem) {
        Ok((e, notes)) => {
            for text in notes {
                emit(Event::Note { id: id.clone(), text });
            }
            e
        }
        Err(e) => return skip(emit, format!("its files could not be read: {e}")),
    };
    emit(Event::ItemStarted { id: id.clone(), title: entry.info.title.clone() });
    let now = unix_now();

    let limits = &config.settings.comments;
    let deep = deep_comments_due(&entry, limits, now) && budget.deep > 0;
    if deep {
        budget.deep -= 1;
    }
    let pass = deep.then_some(CommentPass { limits, cap: limits.deep_max, known: entry.info.comment_count });
    let mut fetched = sources.metadata(id, pass);
    let mut deep_done = deep;
    if deep && let Err(e) = &fetched {
        // A comment problem must not cost the refresh: try again without comments, and the deep pass waits for
        // the next refresh. Rate limits, a missing setup, a stop and "gone" answers are not comment problems.
        let stops = matches!(e, YtError::Cancelled | YtError::Unavailable(_) | YtError::NeedsCookies(_))
            || matches!(e.retry(), Retry::FixSetup | Retry::Backoff(_) | Retry::Offline(_));
        if !stops {
            emit(Event::Note {
                id: id.clone(),
                text: format!("comment pass failed ({e}); metadata fetched without it, comments wait for the next refresh"),
            });
            fetched = sources.metadata(id, None);
            deep_done = false;
        }
    }
    let gone = match fetched {
        Ok(mut probe) => {
            let comments = probe.json.as_object_mut().and_then(|o| o.remove("comments"));
            let thumbnail = match fetch_thumbnail(sources, &probe.json) {
                Ok(t) => t,
                Err(e) => {
                    emit(Event::Note { id: id.clone(), text: format!("thumbnail not checked: {e}") });
                    None
                }
            };
            let fresh = Fresh::Metadata { json: &probe.json, thumbnail };
            let mut refreshed = commit(store, library, &entry, fresh, now, emit)?;
            if deep_done {
                let fetched = tubekeep_files::comments::from_info(comments);
                match library.merge_comments(&refreshed, fetched, now, &now_rfc3339()) {
                    Ok((next, m)) => {
                        store.upsert(&next)?;
                        refreshed = next;
                        emit(Event::Note {
                            id: id.clone(),
                            text: format!(
                                "comments: deep pass brought {} ({} new, {} edited); {} kept from before were not reached this time; {} now kept",
                                m.fetched,
                                m.added,
                                m.edited,
                                m.unseen,
                                m.before + m.added
                            ),
                        });
                    }
                    Err(e) => emit(Event::Note { id: id.clone(), text: format!("comments not merged: {e}") }),
                }
            }
            let subtitles = if budget.subtitles > 0 {
                budget.subtitles -= 1;
                fetch_subtitles(store, library, sources, config, &refreshed, &probe)
            } else {
                Ok(None)
            };
            match subtitles {
                Ok(Some((next, replaced))) => {
                    if !replaced.is_empty() {
                        emit(Event::Note {
                            id: id.clone(),
                            text: format!("subtitles changed on YouTube: {} (the old versions are kept)", replaced.join(", ")),
                        });
                    }
                    refreshed = next;
                }
                Ok(None) => {}
                Err(e) => {
                    let stop = e.retry();
                    emit(Event::Note { id: id.clone(), text: format!("subtitles not fetched: {e}") });
                    // YouTube refusing caption files (HTTP 429) refuses the next ones too: no more this run.
                    if matches!(e, YtError::Subtitles(_)) {
                        budget.subtitles = 0;
                    }
                    // A rate limit or a broken setup ends the run like any other call would.
                    match stop {
                        Retry::FixSetup => return Ok(Outcome::End(RunEnd::NeedsFix { message: e.to_string() })),
                        Retry::Backoff(d) | Retry::Offline(d) => {
                            let until = now + i64::try_from(d.as_secs()).unwrap_or(0);
                            return Ok(Outcome::End(RunEnd::BackOff { until, message: e.to_string() }));
                        }
                        _ => {}
                    }
                }
            }
            if let Some(text) = refreshed_subtitles_note(&entry, &refreshed) {
                emit(Event::Note { id: id.clone(), text });
            }
            if config.community {
                for text in community(store, library, sources, &refreshed)? {
                    emit(Event::Note { id: id.clone(), text });
                }
            }
            return Ok(Outcome::Done);
        }
        Err(YtError::Unavailable(a)) => a,
        // Without cookies an age gate is how YouTube serves the video now: an availability like the others.
        Err(YtError::NeedsCookies(CookieReason::AgeRestricted)) => Availability::AgeRestricted,
        Err(e) => {
            return match e.retry() {
                _ if matches!(e, YtError::Cancelled) => Ok(Outcome::End(RunEnd::Stopped)),
                Retry::FixSetup => Ok(Outcome::End(RunEnd::NeedsFix { message: e.to_string() })),
                Retry::Backoff(d) | Retry::Offline(d) => {
                    let until = now + i64::try_from(d.as_secs()).unwrap_or(0);
                    Ok(Outcome::End(RunEnd::BackOff { until, message: e.to_string() }))
                }
                // Nothing is written: the video stays due and the next run looks again.
                Retry::Never | Retry::FixVideo | Retry::After(_) => skip(emit, e.to_string()),
            };
        }
    };

    if gone == entry.availability() {
        store.refresh_checked(id, now)?;
        emit(Event::Refreshed { id: id.clone(), changed: Vec::new() });
        return Ok(Outcome::Done);
    }
    let recheck = i64::try_from(config.refresh.recheck.as_secs()).unwrap_or(0);
    let confirmed = store
        .refresh_candidates()?
        .into_iter()
        .find(|c| &c.id == id)
        .and_then(|c| c.suspect)
        .is_some_and(|s| s.availability == gone && now >= s.since + recheck);
    if !confirmed {
        store.refresh_suspect(id, Suspect { availability: gone, since: now })?;
        emit(Event::Suspect { id: id.clone(), availability: gone, recheck_after: now + recheck });
        return Ok(Outcome::Waiting);
    }
    commit(store, library, &entry, Fresh::Gone(gone), now, emit)?;
    Ok(Outcome::Done)
}

/// Every subtitle track the settings want that YouTube serves for the video, fetched from the refresh's own
/// JSON (no second page load): tracks the video lacks are added, tracks YouTube changed replace the stored
/// ones, whose old versions are kept. `Some((entry, replaced labels))` when anything was written.
fn fetch_subtitles(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    config: &Config,
    entry: &Entry,
    probe: &tubekeep_ytdlp::Probe,
) -> Result<Option<(Entry, Vec<String>)>, YtError> {
    let mut plan = DownloadPlan::new(&probe.info, config.settings.clone());
    plan.manual_langs.retain(|l| l != "live_chat");
    if plan.manual_langs.is_empty() && plan.auto_langs.is_empty() {
        return Ok(None);
    }
    let work = config.work_root.join(probe.info.id.as_str());
    let saved = work.join(format!("{}.{}", probe.info.id, tubekeep_files::PROBE_JSON));
    std::fs::create_dir_all(&work)
        .and_then(|()| std::fs::write(&saved, serde_json::to_vec(&probe.json).unwrap_or_default()))
        .map_err(|e| YtError::Io(format!("{}: {e}", saved.display())))?;
    plan.info_json = Some(saved);
    let fetched = sources.subtitles(&plan, &work);
    let updated = fetched
        .and_then(|()| library.update_subtitles(entry, &work, &plan.auto_langs, &now_rfc3339()).map_err(|e| YtError::Io(e.to_string())));
    let _ = std::fs::remove_dir_all(&work);
    let up = updated?;
    if up.added.is_empty() && up.replaced.is_empty() {
        return Ok(None);
    }
    let (next, _) = library.read_one(&entry.channel_dir, &entry.stem).map_err(|e| YtError::Io(e.to_string()))?;
    store.upsert(&next).map_err(|e| YtError::Io(e.to_string()))?;
    Ok(Some((next, up.replaced)))
}

/// "subtitles added: es, fr.auto" when the refresh brought tracks.
fn refreshed_subtitles_note(before: &Entry, after: &Entry) -> Option<String> {
    let added: Vec<String> = after.subtitles.iter().filter(|t| !before.subtitles.contains(t)).map(|t| t.label()).collect();
    (!added.is_empty()).then(|| format!("subtitles added: {}", added.join(", ")))
}

/// Writes a definite answer to the files and the index, and reports what changed.
fn commit(
    store: &Store,
    library: &Library,
    entry: &tubekeep_files::Entry,
    fresh: Fresh<'_>,
    now: i64,
    emit: &mut dyn FnMut(Event),
) -> Result<tubekeep_files::Entry, JobError> {
    let id = &entry.info.id;
    let (next, line, notes) = match library.apply_refresh(entry, &now_rfc3339(), fresh) {
        Ok(x) => x,
        Err(e) => {
            emit(Event::Skipped { id: id.clone(), error: format!("the library could not be written: {e}") });
            return Ok(entry.clone());
        }
    };
    for text in notes {
        emit(Event::Note { id: id.clone(), text });
    }
    store.upsert(&next)?;
    store.refresh_checked(id, now)?;
    let changed = line.map(|l| l.changes.names().into_iter().map(str::to_owned).collect()).unwrap_or_default();
    emit(Event::Refreshed { id: id.clone(), changed });
    Ok(next)
}

/// The image yt-dlp's `--write-thumbnail` would save now, so it compares byte for byte with the stored one.
/// yt-dlp walks `thumbnails[]` from the last (best) entry and keeps the first that downloads; the top-level
/// `thumbnail` field is a different image (on real data: a signed-URL JPEG, while the file written was a
/// WebP), so comparing with it would report a change on every refresh. At most [`MAX_THUMB_TRIES`] URLs.
fn fetch_thumbnail(sources: &dyn Sources, json: &serde_json::Value) -> Result<Option<(Vec<u8>, String)>, tubekeep_net::NetError> {
    let listed = json.get("thumbnails").and_then(|t| t.as_array()).into_iter().flatten().rev();
    let urls = listed.filter_map(|t| t.get("url")?.as_str()).chain(json.get("thumbnail").and_then(|t| t.as_str()));
    for url in urls.take(MAX_THUMB_TRIES) {
        if let Some(bytes) = sources.thumbnail(url)? {
            return Ok(Some((bytes, image_ext(url))));
        }
    }
    Ok(None)
}

/// Missing sizes answer 404 quickly; past this many the video has no thumbnail worth comparing.
const MAX_THUMB_TRIES: usize = 5;

/// The image type from a thumbnail URL's path (`…/maxresdefault.webp?…` → `webp`); `jpg` when unclear.
fn image_ext(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    match path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()) {
        Some(e) if matches!(e.as_str(), "jpg" | "jpeg" | "png" | "webp") => e,
        _ => "jpg".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: &str, upload: &str, added: &str, checked: Option<i64>) -> RefreshCandidate {
        RefreshCandidate {
            id: id.parse().expect("id"),
            upload_date: Some(upload.into()),
            added_at: added.into(),
            checked_at: checked,
            suspect: None,
            availability: Availability::Public,
        }
    }

    fn at(s: &str) -> i64 {
        s.parse::<jiff::Timestamp>().expect("ts").as_second()
    }

    #[test]
    fn ladder_slice_and_rechecks() {
        let s = Schedule::default();
        let now = at("2027-01-10T12:00:00Z");
        let cands = vec![
            // Published 2027-01-01, downloaded the same day: +1 d is covered? No: never checked after it.
            cand("aaaaaaaaaaa", "2027-01-01", "2027-01-01T18:00:00Z", None),
            // Published 2027-01-09, downloaded 2027-01-09: +1 d is 2027-01-10 00:00, reached → due.
            cand("bbbbbbbbbbb", "2027-01-09", "2027-01-09T20:00:00Z", None),
            // Published yesterday at 00:00 but downloaded today: the download covers +1 d.
            cand("ccccccccccc", "2027-01-09", "2027-01-10T06:00:00Z", None),
            // An old video checked 100 days ago: slice.
            cand("ddddddddddd", "2010-01-01", "2026-01-01T00:00:00Z", Some(now - 100 * DAY)),
            // An old video checked 10 days ago: not due.
            cand("eeeeeeeeeee", "2010-01-01", "2026-01-01T00:00:00Z", Some(now - 10 * DAY)),
        ];
        let got = due(&cands, now, &s);
        let ids: Vec<(&str, Reason)> = got.iter().map(|(i, r)| (i.as_str(), *r)).collect();
        assert_eq!(
            ids,
            vec![("aaaaaaaaaaa", Reason::Ladder { days: 7 }), ("bbbbbbbbbbb", Reason::Ladder { days: 1 }), ("ddddddddddd", Reason::Oldest),]
        );

        // After the +7 d check, aaaa is quiet until +30 d.
        let mut c = cands.clone();
        c[0].checked_at = Some(now);
        assert!(!due(&c, now + DAY, &s).iter().any(|(i, _)| i.as_str() == "aaaaaaaaaaa"));
        assert!(
            due(&c, at("2027-01-31T00:00:00Z"), &s).iter().any(|(i, r)| i.as_str() == "aaaaaaaaaaa" && *r == Reason::Ladder { days: 30 })
        );

        // A suspect waits for its own timer, then comes first.
        c[3].suspect = Some(Suspect { availability: Availability::Private, since: now });
        assert!(!due(&c, now + 3600, &s).iter().any(|(i, _)| i.as_str() == "ddddddddddd"));
        assert_eq!(due(&c, now + 21 * 3600, &s)[0], ("ddddddddddd".parse().expect("id"), Reason::Recheck));
    }

    #[test]
    fn gone_videos_are_looked_at_weekly() {
        let s = Schedule::default();
        let now = at("2027-01-10T12:00:00Z");
        let mut c = cand("ggggggggggg", "2010-01-01", "2020-01-01T00:00:00Z", Some(now - 8 * DAY));
        c.availability = Availability::Deleted;
        assert_eq!(due(&[c.clone()], now, &s), vec![("ggggggggggg".parse().expect("id"), Reason::StillGone)]);
        c.checked_at = Some(now - 2 * DAY);
        assert!(due(&[c.clone()], now, &s).is_empty(), "checked two days ago: waits for the week");
        // Never checked since the import: due at once (the download counts as the check).
        c.checked_at = None;
        assert_eq!(due(&[c], now, &s).len(), 1);
    }

    #[test]
    fn slice_is_bounded_like_ta() {
        assert_eq!(slice_size(0, 90), 1);
        assert_eq!(slice_size(9_000, 90), 121);
        let s = Schedule::default();
        let now = at("2027-01-10T00:00:00Z");
        let many: Vec<RefreshCandidate> =
            (0..500).map(|i| cand(&format!("v{i:010}"), "2010-01-01", "2020-01-01T00:00:00Z", Some(now - (200 + i) * DAY))).collect();
        let got = due(&many, now, &s);
        assert_eq!(got.len(), slice_size(500, 90));
        assert_eq!(got[0].0.as_str(), "v0000000499", "least recently checked first");
    }

    #[test]
    fn image_types_from_urls() {
        assert_eq!(image_ext("https://i.ytimg.com/vi_webp/x/maxresdefault.webp?v=1"), "webp");
        assert_eq!(image_ext("https://i.ytimg.com/vi/x/hqdefault.jpg"), "jpg");
        assert_eq!(image_ext("https://example/x"), "jpg");
    }
}

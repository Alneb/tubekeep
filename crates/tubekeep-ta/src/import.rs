//! The import itself: TA's files, read; tubekeep's library, written (unless `dry_run`).

use crate::convert::{self, rfc3339, ta_time};
use crate::{Dump, TaError};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tubekeep_core::watch::QueueState;
use tubekeep_core::{Availability, ChannelId, Keep, VideoId};
use tubekeep_files::{FilesError, Fresh, Library, UserState, nfo};
use tubekeep_store::{QueueItem, Store, StoredVotes};
use tubekeep_ytdlp::VideoInfo;

/// How a video file reaches the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// A hard link: no bytes copied, TA's file untouched. Needs one filesystem.
    Link,
    /// A full copy.
    Copy,
}

/// TA's folders, as this machine sees them.
pub struct Source {
    /// TA's `/youtube`: `<channel id>/<video id>.mp4` and the `.vtt` subtitles.
    pub media: PathBuf,
    /// TA's `/cache`: `videos/<c>/<id>.jpg` thumbnails, `channels/<id>_{thumb,banner,tvart}.jpg`.
    /// Without it, thumbnails and channel art are left for the refresh to fetch.
    pub cache: Option<PathBuf>,
}

pub struct Options {
    pub how: How,
    /// Read and check everything, write nothing.
    pub dry_run: bool,
    /// TA keeps one watched flag per video, for everyone; these tubekeep users get it.
    pub watched_by: Vec<String>,
    /// Carry TA's settings over (`appsettings`).
    pub settings: bool,
}

/// What an import did (or, dry, would do). Every video is in exactly one of imported / already / missing /
/// failed.
#[derive(Debug, Default)]
pub struct Report {
    pub videos: usize,
    pub imported: usize,
    pub already: usize,
    /// In TA's index, no media file on disk.
    pub missing: Vec<String>,
    /// `(id, why)`.
    pub failed: Vec<(String, String)>,
    pub bytes: u64,
    pub subtitles: usize,
    pub subtitles_missing: usize,
    pub thumbnails: usize,
    pub thumbnails_missing: usize,
    pub gone: usize,
    pub comment_videos: usize,
    pub comments: usize,
    /// TA's comment documents whose video is not coming over (TA deleted the video but kept its
    /// comments, or the file is missing): `(documents, comments)`, skipped.
    pub comments_orphaned: (usize, usize),
    pub sponsorblock: usize,
    pub watched: usize,
    /// Watched in TA, but no tubekeep user was named to receive it.
    pub watched_unassigned: usize,
    pub channels: usize,
    pub channel_art: usize,
    pub subscriptions: usize,
    /// TA's YouTube playlists written as playlist files.
    pub playlists: usize,
    /// TA's custom playlists that became the first `watched_by` user's own (`(made, left out: no user)`).
    pub custom_playlists: (usize, usize),
    pub pending: usize,
    pub ignored: usize,
    /// Changes made to the settings, and TA settings not carried over.
    pub settings: Vec<String>,
    /// Folders in TA's media folder that are not channels, and media files TA's index does not know.
    pub strays: Vec<String>,
}

fn io_err(p: &Path) -> impl FnOnce(io::Error) -> TaError + '_ {
    move |e| TaError::Io(p.to_owned(), e)
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// Brings one file into the work folder. Video files under `Link` must link (never a silent 2 TB copy);
/// small files fall back to a copy (TA's cache may sit on another disk).
fn bring(from: &Path, to: &Path, how: How, big: bool) -> Result<(), TaError> {
    if how == How::Link {
        match fs::hard_link(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices && big => return Err(TaError::CrossDevice(from.to_owned())),
            Err(e) if big => return Err(TaError::Io(from.to_owned(), e)),
            Err(_) => {}
        }
    }
    fs::copy(from, to).map(|_| ()).map_err(io_err(from))
}

pub fn import(
    dump: &Dump,
    src: &Source,
    lib: &Library,
    store: &Store,
    opts: &Options,
    say: &mut dyn FnMut(String),
) -> Result<Report, TaError> {
    let mut r = Report { videos: dump.videos.len(), ..Report::default() };
    let now = jiff::Timestamp::now().as_second();

    if opts.settings
        && let Some(app) = dump.appsettings()
    {
        let mut st = lib.load_settings()?;
        r.settings = convert::settings(app, &mut st);
        st.check().map_err(|e| TaError::Dump(format!("TA's settings would make an invalid tubekeep setting: {e}")))?;
        if !opts.dry_run {
            lib.save_settings(&st)?;
        }
    }

    channels(dump, src, lib, opts, &mut r)?;
    videos(dump, src, lib, store, opts, now, &mut r, say)?;
    if !opts.dry_run {
        comments(dump, lib, store, &mut r, say)?;
    } else {
        let coming: std::collections::HashSet<&str> =
            dump.videos.iter().filter_map(|v| s(v, "youtube_id")).filter(|id| !r.missing.iter().any(|m| m == id)).collect();
        let mut orphaned = (0, 0);
        dump.each_comment_doc(&mut |doc| {
            let n = doc.get("comment_comments").and_then(Value::as_array).map_or(0, Vec::len);
            if s(&doc, "youtube_id").is_some_and(|id| coming.contains(id)) {
                r.comment_videos += usize::from(n > 0);
                r.comments += n;
            } else {
                orphaned.0 += 1;
                orphaned.1 += n;
            }
            Ok(())
        })?;
        r.comments_orphaned = orphaned;
    }

    for doc in &dump.playlists {
        match convert::playlist(doc, &rfc3339(now)) {
            Some(Ok(p)) => {
                r.playlists += 1;
                if !opts.dry_run {
                    lib.save_playlist(&p)?;
                    store.playlist_put_youtube(&p)?;
                }
            }
            Some(Err(p)) => match opts.watched_by.first() {
                Some(owner) => {
                    r.custom_playlists.0 += 1;
                    if !opts.dry_run {
                        let id = format!("tk-ta-{}", p.id.chars().filter(char::is_ascii_alphanumeric).collect::<String>());
                        if store.playlist(owner, &id)?.is_none() {
                            store.playlist_create(owner, &id, &p.title, &p.fetched_at)?;
                            let held: Vec<VideoId> =
                                p.entries.iter().filter_map(|e| e.id.parse().ok()).filter(|v| store.contains(v).unwrap_or(false)).collect();
                            store.playlist_set_items(owner, &id, &held, &p.fetched_at)?;
                        }
                    }
                }
                None => r.custom_playlists.1 += 1,
            },
            None => {}
        }
    }

    for sub in convert::subscriptions(&dump.channels, &dump.playlists, &rfc3339(now)) {
        if store.sub_get(&sub.id)?.is_none() {
            r.subscriptions += 1;
            if !opts.dry_run {
                store.sub_put(&sub)?;
            }
        }
    }
    queue(dump, store, opts, &mut r)?;
    strays(dump, src, &mut r);

    if !opts.dry_run {
        // The dump goes with the library: TA's raw data (playlists, everything not converted) stays readable.
        let keep = lib.root.join(".tubekeep/import/tubearchivist");
        if !dump.dir.starts_with(&keep) {
            fs::create_dir_all(&keep).map_err(io_err(&keep))?;
            for f in Dump::files(&dump.dir) {
                let to = keep.join(f.file_name().unwrap_or_default());
                fs::copy(&f, &to).map_err(io_err(&f))?;
            }
        }
    }
    Ok(r)
}

/// `tvshow.nfo` with the channel's description, and its art as Jellyfin names it (`poster.jpg`,
/// `banner.jpg`, `fanart.jpg`), for every channel that has videos. Existing files are left alone.
fn channels(dump: &Dump, src: &Source, lib: &Library, opts: &Options, r: &mut Report) -> Result<(), TaError> {
    let with_videos: HashSet<&str> = dump.videos.iter().filter_map(|v| v.pointer("/channel/channel_id").and_then(Value::as_str)).collect();
    for c in &dump.channels {
        let Some(id) = s(c, "channel_id").filter(|id| with_videos.contains(id)) else { continue };
        let Ok(cid) = id.parse::<ChannelId>() else { continue };
        r.channels += 1;
        let name = s(c, "channel_name").unwrap_or(id);
        let dir = lib.root.join(lib.channel_dir_for(&cid, name)?);
        let art: Vec<(PathBuf, PathBuf)> = src
            .cache
            .iter()
            .flat_map(|cache| {
                [("thumb", "poster.jpg"), ("banner", "banner.jpg"), ("tvart", "fanart.jpg")]
                    .map(|(ta, ours)| (cache.join("channels").join(format!("{id}_{ta}.jpg")), dir.join(ours)))
            })
            .filter(|(from, to)| from.is_file() && !to.exists())
            .collect();
        r.channel_art += art.len();
        if opts.dry_run {
            continue;
        }
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let show = dir.join("tvshow.nfo");
        if !show.exists() {
            fs::write(&show, nfo::show(name, id, s(c, "channel_description").unwrap_or(""))).map_err(io_err(&show))?;
        }
        for (from, to) in art {
            bring(&from, &to, How::Copy, false)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn videos(
    dump: &Dump,
    src: &Source,
    lib: &Library,
    store: &Store,
    opts: &Options,
    now: i64,
    r: &mut Report,
    say: &mut dyn FnMut(String),
) -> Result<(), TaError> {
    let total = dump.videos.len();
    for (i, v) in dump.videos.iter().enumerate() {
        if i > 0 && i % 250 == 0 {
            say(format!("{i} of {total} videos looked at, {} imported", r.imported));
        }
        let Some(raw_id) = s(v, "youtube_id") else { continue };
        let Ok(id) = raw_id.parse::<VideoId>() else {
            r.failed.push((raw_id.to_owned(), "not a video id".into()));
            continue;
        };
        if store.contains(&id)? {
            r.already += 1;
            continue;
        }
        let Some(media_url) = s(v, "media_url") else {
            r.missing.push(raw_id.to_owned());
            continue;
        };
        let media = src.media.join(media_url);
        if !media.is_file() {
            r.missing.push(raw_id.to_owned());
            continue;
        }
        if opts.dry_run {
            r.imported += 1;
            r.bytes += fs::metadata(&media).map(|m| m.len()).unwrap_or(0);
            for t in convert::tracks(v) {
                if src.media.join(&t.media_url).is_file() { r.subtitles += 1 } else { r.subtitles_missing += 1 }
            }
            if thumb_path(src, raw_id).is_some_and(|p| p.is_file()) {
                r.thumbnails += 1
            } else {
                r.thumbnails_missing += 1
            }
            r.gone += usize::from(v.get("active") == Some(&json!(false)));
            r.sponsorblock += usize::from(convert::segments(v).is_some());
            count_watched(v, opts, r);
            continue;
        }
        match one(v, &id, &media, src, lib, store, opts, now, r) {
            Ok(()) => r.imported += 1,
            Err(e @ TaError::CrossDevice(_)) => return Err(e),
            Err(e) => r.failed.push((raw_id.to_owned(), e.to_string())),
        }
    }
    Ok(())
}

fn count_watched(v: &Value, opts: &Options, r: &mut Report) -> bool {
    let watched = v.pointer("/player/watched") == Some(&json!(true));
    if watched {
        if opts.watched_by.is_empty() { r.watched_unassigned += 1 } else { r.watched += 1 }
    }
    watched
}

fn thumb_path(src: &Source, id: &str) -> Option<PathBuf> {
    let first = id.chars().next()?.to_lowercase().to_string();
    src.cache.as_ref().map(|c| c.join("videos").join(first).join(format!("{id}.jpg")))
}

/// One video: TA's files gathered in a work folder the way yt-dlp leaves a download, then the same
/// `finalize` a download goes through (names, sidecars, .nfo, subtitle conversion).
#[allow(clippy::too_many_arguments)]
fn one(
    v: &Value,
    id: &VideoId,
    media: &Path,
    src: &Source,
    lib: &Library,
    store: &Store,
    opts: &Options,
    now: i64,
    r: &mut Report,
) -> Result<(), TaError> {
    let json = convert::info_json(v).ok_or_else(|| TaError::Dump("no channel id".into()))?;
    let info = VideoInfo::from_json(&json).map_err(|e| TaError::Dump(e.to_string()))?;
    let work = lib.work_dir().join(format!("ta-{id}"));
    if work.exists() {
        fs::remove_dir_all(&work).map_err(io_err(&work))?;
    }
    fs::create_dir_all(&work).map_err(io_err(&work))?;
    let result = (|| {
        let ext = media.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
        bring(media, &work.join(format!("{id}.{ext}")), opts.how, true)?;
        let mut auto = Vec::new();
        for t in convert::tracks(v) {
            let from = src.media.join(&t.media_url);
            if !from.is_file() {
                r.subtitles_missing += 1;
                continue;
            }
            let ext = from.extension().and_then(|e| e.to_str()).unwrap_or("vtt");
            bring(&from, &work.join(format!("{id}.{}.{ext}", t.lang)), opts.how, false)?;
            r.subtitles += 1;
            if t.auto {
                auto.push(t.lang);
            }
        }
        match thumb_path(src, id.as_str()).filter(|p| p.is_file()) {
            Some(p) => {
                bring(&p, &work.join(format!("{id}.jpg")), How::Copy, false)?;
                r.thumbnails += 1;
            }
            None => r.thumbnails_missing += 1,
        }
        let desc = s(v, "description").unwrap_or("");
        if !desc.is_empty() {
            let p = work.join(format!("{id}.description"));
            fs::write(&p, desc).map_err(io_err(&p))?;
        }
        let p = work.join(format!("{id}.info.json"));
        fs::write(&p, serde_json::to_vec(&json).unwrap_or_default()).map_err(io_err(&p))?;

        let added = ta_time(v.get("date_downloaded")).map_or(now, |(t, _)| t);
        let state = UserState { keep: Keep::Archive, added_at: rfc3339(added), comments_deep_at: None };
        let (mut entry, _notes) = lib.finalize(&work, &info, &json, &auto, state).map_err(|e| match e {
            FilesError::Exists(p) => {
                TaError::Dump(format!("{} is already in the library but not in the index: run `tubekeep rebuild`", p.display()))
            }
            e => e.into(),
        })?;
        r.bytes += v.get("media_size").and_then(Value::as_u64).unwrap_or(0);

        // TA marks a video it can no longer find on YouTube inactive; it does not record whether it went
        // private or was deleted. tubekeep's refresh tells the two apart later.
        if v.get("active") == Some(&json!(false)) {
            let at = ta_time(v.get("vid_last_refresh")).map_or(now, |(t, _)| t);
            entry = lib.apply_refresh(&entry, &rfc3339(at), Fresh::Gone(Availability::Deleted))?.0;
            r.gone += 1;
        }
        store.upsert(&entry)?;

        let fetched = ta_time(v.get("vid_last_refresh")).map_or(now, |(t, _)| t);
        let sb = convert::segments(v);
        let votes = convert::votes(v);
        if let Some((at, segs)) = &sb {
            store.sponsorblock_put(id, &rfc3339(at.unwrap_or(fetched)), &serde_json::to_string(segs).unwrap_or_else(|_| "[]".into()))?;
            r.sponsorblock += 1;
        }
        if let Some(vt) = &votes {
            store
                .votes_put(id, &StoredVotes { fetched_at: rfc3339(fetched), likes: vt.likes, dislikes: vt.dislikes, rating: vt.rating })?;
        }
        if sb.is_some() || votes.is_some() {
            let file = json!({"fetched_at": rfc3339(fetched), "sponsorblock": sb.as_ref().map(|(_, s)| s), "votes": votes});
            lib.write_sidecar(&entry, ".community.json", &serde_json::to_vec_pretty(&file).unwrap_or_default())?;
        }
        if count_watched(v, opts, r) {
            let at = ta_time(v.pointer("/player/watched_date")).map_or(added, |(t, _)| t);
            for user in &opts.watched_by {
                store.set_watched(user, id, true, &rfc3339(at))?;
            }
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

/// TA's comments, one document per video, streamed: `<stem>.comments.json.zst` for each imported video
/// that has none yet. The deeper comment pass (docs/COMMENTS.md) merges more in later.
fn comments(dump: &Dump, lib: &Library, store: &Store, r: &mut Report, say: &mut dyn FnMut(String)) -> Result<(), TaError> {
    dump.each_comment_doc(&mut |doc| {
        let orphan = |r: &mut Report| {
            r.comments_orphaned.0 += 1;
            r.comments_orphaned.1 += doc.get("comment_comments").and_then(Value::as_array).map_or(0, Vec::len);
            Ok(())
        };
        let Some(id) = s(&doc, "youtube_id").and_then(|i| i.parse::<VideoId>().ok()) else { return orphan(r) };
        let Some(d) = store.video(&id)? else { return orphan(r) };
        if d.has_comments {
            return Ok(());
        }
        let list = convert::comments(&doc);
        if list.is_empty() {
            return Ok(());
        }
        let (mut entry, _) = lib.read_one(&d.channel_dir, &d.stem)?;
        let packed = zstd::encode_all(serde_json::to_vec(&list).unwrap_or_default().as_slice(), 19)
            .map_err(|e| TaError::Io(lib.root.join(&d.channel_dir), e))?;
        lib.write_sidecar(&entry, ".comments.json.zst", &packed)?;
        entry.has_comments = true;
        store.upsert(&entry)?;
        r.comment_videos += 1;
        r.comments += list.len();
        if r.comment_videos.is_multiple_of(500) {
            say(format!("comments: {} videos", r.comment_videos));
        }
        Ok(())
    })
}

/// TA's download queue: `pending` stays pending, `ignore` becomes ignored. Items already known are left.
fn queue(dump: &Dump, store: &Store, opts: &Options, r: &mut Report) -> Result<(), TaError> {
    for d in &dump.downloads {
        let Some(id) = s(d, "youtube_id").and_then(|i| i.parse::<VideoId>().ok()) else { continue };
        let state = match s(d, "status") {
            Some("pending") => QueueState::Pending { priority: false },
            Some("ignore") => QueueState::Ignored,
            _ => continue,
        };
        if store.contains(&id)? || store.queue_get(&id)?.is_some() {
            continue;
        }
        let at = ta_time(d.get("timestamp")).map_or_else(tubekeep_files::now_rfc3339, |(t, _)| rfc3339(t));
        let mut item = QueueItem::pending(id, Keep::Archive, false, at, Some("TubeArchivist import".into()));
        item.title = s(d, "title").unwrap_or("").to_owned();
        item.channel_name = s(d, "channel_name").unwrap_or("").to_owned();
        if state == QueueState::Ignored {
            r.ignored += 1
        } else {
            r.pending += 1
        }
        item.state = state;
        if !opts.dry_run {
            store.queue_put(&item, false)?;
        }
    }
    Ok(())
}

/// What sits in TA's media folder without being in its index: folders that are not channels, and media
/// files no document points at. Reported, never touched.
fn strays(dump: &Dump, src: &Source, r: &mut Report) {
    let known: HashSet<&str> = dump.videos.iter().filter_map(|v| s(v, "media_url")).collect();
    let Ok(rd) = fs::read_dir(&src.media) else {
        r.strays.push(format!("{}: not readable", src.media.display()));
        return;
    };
    let mut not_channels = Vec::new();
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    for e in rd.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !e.path().is_dir() {
            continue;
        }
        if name.parse::<ChannelId>().is_err() {
            not_channels.push(name);
            continue;
        }
        for f in fs::read_dir(e.path()).into_iter().flatten().filter_map(Result::ok) {
            let fname = f.file_name().to_string_lossy().into_owned();
            let is_media = Path::new(&fname).extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x, "mp4" | "mkv" | "webm"));
            if is_media && !known.contains(format!("{name}/{fname}").as_str()) {
                *unknown.entry(name.clone()).or_default() += 1;
            }
        }
    }
    not_channels.sort();
    for n in not_channels {
        r.strays.push(format!("{n}/: not a channel folder (skipped)"));
    }
    for (dir, n) in unknown {
        r.strays.push(format!("{dir}/: {n} video file(s) TubeArchivist's index does not list (skipped)"));
    }
}

//! The download runner: one worker that drains the SQLite queue, one video at a time.
//!
//! Each video goes through five named stages — probe, download, files, index, community — and every stage
//! is reported as an [`Event`], so the CLI prints it and the server's task tray shows it; nothing runs
//! silently. What happens after a failure is never decided here by reading text: yt-dlp's errors arrive
//! typed ([`YtError`]) with their policy ([`Retry`]), and [`decide`] maps that policy onto the queue by
//! exhaustive match.
//!
//! **Restart-safe by construction.** An item leaves the queue only after its files are in the library and
//! its row is in the index. A crash, a kill or the stop button at any earlier point leaves it pending, with
//! yt-dlp's partial files in `<work>/<id>/`, which the next attempt resumes.
//!
//! **One runner per library**, enforced by [`RunLock`]. Callers take the lock; [`run`] assumes it is held.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tubekeep_core::watch::QueueState;
use tubekeep_core::{Availability, DownloadSettings, VideoId, YtVideoId};
use tubekeep_files::{Entry, FilesError, Library, UserState, now_rfc3339};
use tubekeep_net::{NetError, Segment, Votes};
use tubekeep_store::{QueueItem, Store, StoreError, StoredVotes};
use tubekeep_ytdlp::{CommentPass, DownloadPlan, Listing, Probe, Progress, Retry, YtDlp, YtError};

mod collections;
mod control;
mod refresh;
mod scan;
mod transcripts;
pub use collections::{CollectionsReport, refresh_collections};
pub use control::{Jitter, LockError, RunLock, Stop};
pub use refresh::{Groups, Reason, RefreshReport, Schedule, due, refresh};
pub use scan::{Found, Resolved, playlist_url, resolve, scan, tab_url};
pub use transcripts::{TranscriptReport, index_transcripts};

#[cfg(test)]
mod tests;

/// Everything the runner fetches from outside. The real one is [`Live`]; tests use a fake, so the
/// queue logic is tested without YouTube.
pub trait Sources {
    /// The metadata before a download; with `comments`, the comments too (the download then reads them from it).
    fn probe(&self, id: &YtVideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError>;
    fn download(
        &self,
        plan: &DownloadPlan,
        work: &Path,
        cancelled: &dyn Fn() -> bool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<(), YtError>;
    /// Only the plan's subtitle tracks, into `work` (a refresh filling gaps).
    fn subtitles(&self, plan: &DownloadPlan, work: &Path) -> Result<(), YtError>;
    fn sponsorblock(&self, id: &YtVideoId) -> Result<Vec<Segment>, NetError>;
    fn votes(&self, id: &YtVideoId) -> Result<Option<Votes>, NetError>;
    /// Metadata only, for a refresh (no format may fail it); with `comments`, also a comment pass (the JSON
    /// then carries a `comments` array).
    fn metadata(&self, id: &YtVideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError>;
    /// The image at a thumbnail URL; `None` when the server has none.
    fn thumbnail(&self, url: &str) -> Result<Option<Vec<u8>>, NetError>;
    /// Title and channel from YouTube's oEmbed (a name for a queued video before its probe). Fakes need not.
    fn oembed(&self, _id: &YtVideoId) -> Result<Option<(String, String)>, NetError> {
        Ok(None)
    }
    /// A flat listing of a channel tab or a playlist, the first `cap` entries (`None`: all).
    fn list(&self, url: &str, cap: Option<u32>) -> Result<Listing, YtError>;
}

/// yt-dlp for the video, SponsorBlock and Return YouTube Dislike for the community data.
pub struct Live {
    pub ytdlp: YtDlp,
}

impl Sources for Live {
    fn probe(&self, id: &YtVideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
        self.ytdlp.probe_for_download(id, comments)
    }
    fn download(
        &self,
        plan: &DownloadPlan,
        work: &Path,
        cancelled: &dyn Fn() -> bool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<(), YtError> {
        self.ytdlp.download(plan, work, cancelled, on_progress)
    }
    fn subtitles(&self, plan: &DownloadPlan, work: &Path) -> Result<(), YtError> {
        self.ytdlp.fetch_subtitles(plan, work)
    }
    fn sponsorblock(&self, id: &YtVideoId) -> Result<Vec<Segment>, NetError> {
        tubekeep_net::fetch_sponsorblock(id)
    }
    fn votes(&self, id: &YtVideoId) -> Result<Option<Votes>, NetError> {
        tubekeep_net::fetch_ryd(id)
    }
    fn metadata(&self, id: &YtVideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
        self.ytdlp.probe_metadata(id, comments)
    }
    fn thumbnail(&self, url: &str) -> Result<Option<Vec<u8>>, NetError> {
        tubekeep_net::fetch_thumbnail(url)
    }
    fn oembed(&self, id: &YtVideoId) -> Result<Option<(String, String)>, NetError> {
        tubekeep_net::fetch_oembed(id)
    }
    fn list(&self, url: &str, cap: Option<u32>) -> Result<Listing, YtError> {
        self.ytdlp.list(url, cap)
    }
}

/// How the runner behaves. Defaults follow TA's (pause 10 s ± 50 %, three tries for a transient error).
#[derive(Debug, Clone)]
pub struct Config {
    /// Per-video scratch directories live under here (`<work_root>/<id>/`).
    pub work_root: PathBuf,
    pub settings: DownloadSettings,
    /// Base pause between two videos; each pause is this × [0.5, 1.5).
    pub pause: Duration,
    /// A transient error (network, unknown) is tried this many times before the item is failed.
    pub max_attempts: u32,
    /// How long a live or upcoming video waits before it is looked at again.
    pub live_wait: Duration,
    /// Fetch SponsorBlock and RYD after each download and each refresh.
    pub community: bool,
    /// When videos already in the library are looked at again.
    pub refresh: Schedule,
}

impl Config {
    pub fn new(work_root: PathBuf) -> Config {
        Config {
            work_root,
            settings: DownloadSettings::default(),
            pause: Duration::from_secs(10),
            max_attempts: 3,
            live_wait: Duration::from_secs(6 * 3600),
            community: true,
            refresh: Schedule::default(),
        }
    }

    /// The refresh's pace from Settings → Schedule.
    pub fn with_schedule(mut self, s: &tubekeep_core::ScheduleSettings) -> Config {
        self.refresh = Schedule::from_limits(&s.refresh);
        self
    }

    /// The library's download settings applied: they also carry the pause between requests.
    pub fn with_settings(mut self, settings: DownloadSettings) -> Config {
        self.pause = Duration::from_secs(settings.pause_seconds.into());
        self.settings = settings;
        self
    }
}

/// The five stages of one video, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Read the metadata (yt-dlp -J); decide subtitles and captions.
    Probe,
    /// yt-dlp writes the media and every sidecar into the work directory.
    Download,
    /// Move into the library under the readable name; write .nfo, compressed sidecars, converted subtitles.
    Files,
    /// Add the row to the SQLite index and take the item off the queue.
    Index,
    /// SponsorBlock segments and RYD votes; failures here are notes, never a failed download.
    Community,
}

impl Stage {
    pub const COUNT: usize = 5;

    /// `(number, name)` for log lines like `[2/5 download]`.
    pub fn label(self) -> (usize, &'static str) {
        match self {
            Stage::Probe => (1, "probe"),
            Stage::Download => (2, "download"),
            Stage::Files => (3, "files"),
            Stage::Index => (4, "index"),
            Stage::Community => (5, "community"),
        }
    }
}

/// What the runner reports, in order. Serializable as-is for the server's event stream.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    RunStarted {
        pending: usize,
    },
    ItemStarted {
        id: YtVideoId,
        title: String,
    },
    /// The metadata arrived: the title and channel (a video queued by id alone had neither).
    Described {
        id: YtVideoId,
        title: String,
        channel: String,
    },
    Stage {
        id: YtVideoId,
        stage: Stage,
        detail: String,
    },
    /// At most a few per second (throttled here, so no consumer has to).
    Progress {
        id: YtVideoId,
        fraction: Option<f64>,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        /// What is being fetched (subtitles, thumbnail, then video and audio for a merged download).
        part: tubekeep_ytdlp::Part,
        /// That stream's format, when it is one.
        stream: Option<tubekeep_ytdlp::Stream>,
        speed: Option<f64>,
        eta_seconds: Option<u64>,
    },
    /// Something non-fatal worth reading (a subtitle that would not convert, SponsorBlock unreachable…).
    Note {
        id: YtVideoId,
        text: String,
    },
    ItemDone {
        id: YtVideoId,
        path: String,
    },
    /// Held back after a transient error; the run goes on with other videos.
    ItemWaiting {
        id: YtVideoId,
        until: i64,
        error: String,
    },
    /// Failed for good until a human retries (gone from YouTube, needs cookies, out of attempts).
    ItemFailed {
        id: YtVideoId,
        error: String,
    },
    /// The pause between two videos.
    Pause {
        seconds: f64,
    },
    /// A wait inside the current video: yt-dlp's spacing between subtitle files, or YouTube asking it to wait.
    Wait {
        id: YtVideoId,
        seconds: f64,
        why: String,
    },
    /// A refresh got its answer and wrote it; `changed` names the fields (empty: nothing new).
    Refreshed {
        id: YtVideoId,
        changed: Vec<String>,
    },
    /// YouTube said the video is gone; it is looked at again after `recheck_after` before that is believed.
    Suspect {
        id: YtVideoId,
        availability: Availability,
        recheck_after: i64,
    },
    /// A refresh could not get an answer this time; nothing was written and the video stays due.
    Skipped {
        id: YtVideoId,
        error: String,
    },
    /// A subscription scan begins.
    ScanStarted {
        subscriptions: usize,
    },
    /// One subscription was listed: `added` new videos queued (`error`: it could not be, the scan went on).
    Scanned {
        id: String,
        name: String,
        listed: usize,
        added: u32,
        error: Option<String>,
    },
    /// A refresh's numbers so far (after each video) and at its end ([`refresh::RefreshReport::end`] set).
    RefreshReport {
        report: refresh::RefreshReport,
    },
    /// For a scan, `done` counts the videos queued and `failed` the subscriptions that could not be listed.
    RunFinished {
        end: RunEnd,
        done: usize,
        failed: usize,
        waiting: usize,
    },
}

/// Why a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum RunEnd {
    /// Nothing left to do now (items still waiting for their retry time may remain).
    Drained,
    /// The stop button.
    Stopped,
    /// The setup is broken for every video (bot wall, JS runtime, yt-dlp, the library disk): fix it, then
    /// run again. The item that hit it is untouched and pending.
    NeedsFix { message: String },
    /// YouTube is throttling: nothing should run before `until` (unix seconds).
    BackOff { until: i64, message: String },
}

/// Only store failures end a run as an error: without the queue there is nothing to run.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("the index database: {0}")]
    Store(#[from] StoreError),
}

/// What the queue does with an item after a failure (see [`decide`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    /// Pending, untouched; the run ends.
    Stop(RunEnd),
    /// Pending again at `until`, one attempt used; the run goes on.
    Wait { until: i64 },
    /// Pending again at `until` for a reason that is no failure (a live stream); no attempt used.
    Later { until: i64 },
    /// Failed; the run goes on.
    Fail,
    /// Pending again at `until`, and the run ends (rate limit: this item and every other one waits).
    WaitAndStop { until: i64, end: RunEnd },
}

/// The one place that turns a typed failure into a queue decision. `attempts` counts earlier failures.
fn decide(err: &YtError, attempts: u32, now: i64, max_attempts: u32) -> Verdict {
    let at = |d: Duration| now + i64::try_from(d.as_secs()).unwrap_or(i64::MAX / 2);
    match err.retry() {
        _ if matches!(err, YtError::Cancelled) => Verdict::Stop(RunEnd::Stopped),
        Retry::Never | Retry::FixVideo => Verdict::Fail,
        Retry::After(_) if attempts + 1 >= max_attempts => Verdict::Fail,
        Retry::After(d) => Verdict::Wait { until: at(d) },
        Retry::FixSetup => Verdict::Stop(RunEnd::NeedsFix { message: err.to_string() }),
        Retry::Backoff(d) => {
            let until = at(d);
            Verdict::WaitAndStop { until, end: RunEnd::BackOff { until, message: err.to_string() } }
        }
        // No attempt is spent: the video did nothing wrong, the machine is offline.
        Retry::Offline(d) => Verdict::Stop(RunEnd::BackOff { until: at(d), message: err.to_string() }),
    }
}

/// How a files error is handled: a disk that cannot be written stops the run (every video would fail the
/// same way); anything about this one video's files fails the item.
fn files_verdict(err: &FilesError) -> Verdict {
    match err {
        FilesError::Io { .. } => Verdict::Stop(RunEnd::NeedsFix { message: format!("the library could not be written: {err}") }),
        FilesError::NoMedia(_) | FilesError::Exists(_) | FilesError::Json { .. } | FilesError::Info { .. } => Verdict::Fail,
    }
}

pub fn unix_now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// Drains the queue until it is empty, stopped, or blocked. The caller holds the [`RunLock`].
pub fn run(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    config: &Config,
    stop: &Stop,
    emit: &mut dyn FnMut(Event),
) -> Result<RunEnd, JobError> {
    let mut jitter = Jitter::from_clock();
    for text in prune_work(store, &config.work_root)? {
        eprintln!("[work] {text}");
    }
    let (mut done, mut failed, mut waiting) = (0, 0, 0);
    let mut art_tried = std::collections::HashSet::new();
    emit(Event::RunStarted { pending: store.queue_pending_count()? });
    let mut first = true;
    // When YouTube was last asked something: the pause between two videos counts from there, so the time spent
    // filing (which asks YouTube nothing) is part of it.
    let mut last_asked: Option<std::time::Instant> = None;
    let end = loop {
        if stop.requested() {
            break RunEnd::Stopped;
        }
        let Some(item) = store.queue_next_in(unix_now(), config.settings.queue_newest_first)? else { break RunEnd::Drained };
        if !first {
            let pause = jitter.pause(config.pause).saturating_sub(last_asked.map_or(Duration::ZERO, |t| t.elapsed()));
            if !pause.is_zero() {
                emit(Event::Pause { seconds: pause.as_secs_f64() });
                if stop.sleep(pause) {
                    break RunEnd::Stopped;
                }
            }
        }
        first = false;
        let id = item.id.clone();
        emit(Event::ItemStarted { id: id.clone(), title: item.title.clone() });
        let outcome = one(store, library, sources, config, stop, &item, &mut art_tried, &mut last_asked, emit);
        // An item that ended before a time was noted (an early failure): YouTube was asked until now.
        if last_asked.is_none() {
            last_asked = Some(std::time::Instant::now());
        }
        let verdict = match outcome? {
            Ok(path) => {
                done += 1;
                emit(Event::ItemDone { id, path });
                continue;
            }
            Err((verdict, message)) => {
                apply(store, &config.work_root, &item, &verdict, &message, emit)?;
                verdict
            }
        };
        match verdict {
            Verdict::Fail => failed += 1,
            Verdict::Wait { .. } | Verdict::Later { .. } => waiting += 1,
            Verdict::Stop(end) => break end,
            Verdict::WaitAndStop { end, .. } => {
                waiting += 1;
                break end;
            }
        }
    };
    emit(Event::RunFinished { end: end.clone(), done, failed, waiting });
    Ok(end)
}

/// Removes the work folders of videos no longer waiting in the queue (failed, removed, ignored): what is
/// left of a pending one is kept, yt-dlp resumes from it. Returns notes for folders that could not go.
pub fn prune_work(store: &Store, work_root: &std::path::Path) -> Result<Vec<String>, JobError> {
    let Ok(dirs) = std::fs::read_dir(work_root) else { return Ok(Vec::new()) };
    let waiting: std::collections::HashSet<String> = store
        .queue_list()?
        .into_iter()
        .filter(|q| matches!(q.state, QueueState::Pending { .. }))
        .map(|q| q.id.as_str().to_owned())
        .collect();
    let mut notes = Vec::new();
    for d in dirs.flatten() {
        let name = d.file_name().to_string_lossy().into_owned();
        // Only the downloader's own folders (named by video id): `ta-<id>` belongs to an import that may be running.
        if name.parse::<YtVideoId>().is_err() || waiting.contains(&name) || !d.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if let Err(e) = std::fs::remove_dir_all(d.path()) {
            notes.push(format!("could not remove {}: {e}", d.path().display()));
        }
    }
    Ok(notes)
}

/// Saves a channel's avatar and banner from a listing that names them, where the folder has none yet.
/// Returns notes; a picture that cannot be fetched never fails anything.
pub fn channel_pictures(library: &Library, sources: &dyn Sources, channel_dir: &str, listing: &Listing) -> Vec<String> {
    use tubekeep_files::ChannelArt;
    let mut notes = Vec::new();
    for (art, url) in [(ChannelArt::Poster, &listing.avatar_url), (ChannelArt::Banner, &listing.banner_url)] {
        let Some(url) = url else { continue };
        if library.has_channel_art(channel_dir, art) {
            continue;
        }
        match sources.thumbnail(url) {
            Ok(Some(bytes)) => {
                if let Err(e) = library.save_channel_art(channel_dir, art, &bytes) {
                    notes.push(format!("channel {}: {e}", art.file()));
                }
            }
            Ok(None) => {}
            Err(e) => notes.push(format!("channel {}: {e}", art.file())),
        }
    }
    notes
}

/// Records a verdict in the queue and reports it.
fn apply(
    store: &Store,
    work_root: &std::path::Path,
    item: &QueueItem,
    verdict: &Verdict,
    message: &str,
    emit: &mut dyn FnMut(Event),
) -> Result<(), JobError> {
    let id = &item.id;
    match verdict {
        Verdict::Fail => {
            store.queue_set_state(id, &QueueState::Failed { message: message.to_owned() })?;
            // A retry starts clean (maybe in another format); half a download is not kept for a failure.
            let _ = std::fs::remove_dir_all(work_root.join(id.as_str()));
            emit(Event::ItemFailed { id: id.clone(), error: message.to_owned() });
        }
        Verdict::Wait { until } | Verdict::WaitAndStop { until, .. } => {
            store.queue_wait(id, *until, message)?;
            emit(Event::ItemWaiting { id: id.clone(), until: *until, error: message.to_owned() });
        }
        Verdict::Later { until } => {
            store.queue_postpone(id, *until, message)?;
            emit(Event::ItemWaiting { id: id.clone(), until: *until, error: message.to_owned() });
        }
        // Untouched: the item is fine, the setup or the user stopped it.
        Verdict::Stop(_) => {}
    }
    Ok(())
}

/// One video through the five stages. The outer `Result` is a store failure (ends the run); the inner one
/// is this video's outcome: the library path, or a verdict with its message.
#[allow(clippy::too_many_arguments)] // the run's parts, each distinct; private to `run`
fn one(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    config: &Config,
    stop: &Stop,
    item: &QueueItem,
    art_tried: &mut std::collections::HashSet<String>,
    last_asked: &mut Option<std::time::Instant>,
    emit: &mut dyn FnMut(Event),
) -> Result<Result<String, (Verdict, String)>, JobError> {
    *last_asked = None;
    let id = &item.id;
    let stage = |emit: &mut dyn FnMut(Event), stage: Stage, detail: String| emit(Event::Stage { id: id.clone(), stage, detail });
    let yt_fail = |e: YtError| (decide(&e, item.attempts, unix_now(), config.max_attempts), e.to_string());

    // Comments come with the probe (the download then runs from the probe's JSON, one page load per video), or,
    // when the settings say so, in a call of their own once the video is filed (TubeArchivist's way).
    let s = &config.settings;
    let after = s.comments.max > 0 && s.comments.when == tubekeep_core::CommentTiming::AfterFiling;
    // A replacement (Big files) wants only the media file: no comments, and nothing at all from YouTube when the
    // old file could not be freed anyway.
    let replacing = match item.replace_height {
        Some(_) => store.location(id)?,
        None => None,
    };
    if let Some((dir, stem)) = &replacing
        && let Ok((entry, _)) = library.read_one(dir, stem)
        && entry.media_rel_path().is_some_and(|rel| tubekeep_files::chapters::shared(&library.root.join(rel)))
    {
        return Ok(Err((Verdict::Fail, format!("not replaced: {}", tubekeep_files::chapters::SHARED))));
    }
    let pass = (s.comments.max > 0 && !after && replacing.is_none()).then_some(CommentPass {
        limits: &s.comments,
        cap: s.comments.max,
        known: None,
    });
    let what =
        if pass.is_some() { format!("reading the metadata and up to {} comments", s.comments.max) } else { "reading the metadata".into() };
    stage(emit, Stage::Probe, what);
    let probe = match sources.probe(id, pass) {
        Ok(p) => p,
        Err(e) => return Ok(Err(yt_fail(e))),
    };
    let info = &probe.info;
    store.queue_describe(id, &info.title, &info.channel_name)?;
    emit(Event::Described { id: id.clone(), title: info.title.clone(), channel: info.channel_name.clone() });
    if info.live_now {
        // Not an error and not an attempt: there is simply nothing final to download yet.
        let until = unix_now() + i64::try_from(config.live_wait.as_secs()).unwrap_or(0);
        return Ok(Err((Verdict::Later { until }, "live, upcoming or still processing; looked at again later".into())));
    }
    // Only the media file of a kept video, downloaded again smaller (Statistics → Big files).
    if let (Some(height), Some((dir, stem))) = (item.replace_height, &replacing) {
        return replace_one(store, library, sources, config, stop, item, &probe, height, (dir.as_str(), stem.as_str()), emit);
    }
    let mut plan = DownloadPlan::new(id, info, config.settings.clone());
    if let Some(path) = adopt(store, library, config, item, info, &plan, emit)? {
        return Ok(Ok(path));
    }
    // Machine-translated captions are what YouTube refuses first (HTTP 429), and they only follow the original
    // track: the download takes the original, the refresh's "missing" group brings the translations a few a night.
    let wanted = plan.wanted_tracks();
    if !plan.translated_langs.is_empty() {
        emit(Event::Note {
            id: id.clone(),
            text: format!("machine-translated captions ({}) come with the next nightly refreshes", plan.translated_langs.join(", ")),
        });
        plan = plan.without_translations();
    }
    plan.audio_only = item.audio_only || plan.long_audio;
    // A long video kept smaller says so, with its length, so the choice is never a mystery.
    let long = info.duration_seconds.map(|d| format!("long video ({}:{:02} h)", d / 3600, d % 3600 / 60)).unwrap_or_default();
    if plan.long_audio && !item.audio_only {
        emit(Event::Note { id: id.clone(), text: format!("{long}: audio only, as Settings → Downloads → Long videos say") });
    } else if let (Some(cap), false) = (plan.long_cap, plan.audio_only) {
        emit(Event::Note { id: id.clone(), text: format!("{long}: at most {cap}p, as Settings → Downloads → Long videos say") });
    }
    if after {
        plan.settings.comments.max = 0;
    }
    // SponsorBlock before the download (its own server, no rate limit): its segments become chapters in the one
    // rewrite after the download, so the file is not rewritten again for them later.
    let segments = config.community.then(|| sources.sponsorblock(id));
    let langs = |l: &[String]| if l.is_empty() { "none".to_owned() } else { l.join(",") };
    stage(
        emit,
        Stage::Probe,
        format!(
            "“{}” — {} · subtitles: {} · auto captions: {} · dubs: {}",
            info.title,
            info.channel_name,
            langs(&plan.manual_langs),
            langs(&plan.auto_langs),
            langs(&plan.dub_langs)
        ),
    );
    // "Made by people" needs YouTube's label, which only some of its answers carry: say so rather than nothing.
    let unlabelled = tubekeep_ytdlp::unlabelled_dubs(info, &plan.settings);
    if !unlabelled.is_empty() {
        emit(Event::Note {
            id: id.clone(),
            text: format!(
                "dubs not kept: {} (YouTube did not say this time whether people or its AI made them; \"all\" keeps them)",
                unlabelled.join(", ")
            ),
        });
    }
    if stop.requested() {
        return Ok(Err((Verdict::Stop(RunEnd::Stopped), "stopped".into())));
    }

    let work = config.work_root.join(id.as_str());
    // Not written (a full disk, say): the download asks YouTube again, as it always could.
    let saved = work.join(format!("{id}.{}", tubekeep_files::PROBE_JSON));
    if std::fs::create_dir_all(&work).and_then(|()| std::fs::write(&saved, serde_json::to_vec(&probe.json).unwrap_or_default())).is_ok() {
        plan.info_json = Some(saved.clone());
    }
    stage(emit, Stage::Download, format!("into {}", work.display()));
    let done = fetch_media(sources, &mut plan, &work, stop, id, emit);
    // YouTube's part ends with the streams (yt-dlp's merge runs after them, but asks nothing).
    *last_asked = Some(std::time::Instant::now());
    if let Err(e) = done {
        return Ok(Err(yt_fail(e)));
    }
    let _ = std::fs::remove_file(&saved);

    stage(emit, Stage::Files, "moving into the library, writing sidecars".into());
    let state = UserState { keep: item.keep, added_at: now_rfc3339(), comments_deep_at: None };
    let first_of_channel = library.channel_dir_for(&info.channel_id, &info.channel_name).ok();
    let mut entry = match library.finalize(&work, info, &probe.json, &plan.auto_langs, state) {
        Ok((entry, notes)) => {
            for text in notes {
                emit(Event::Note { id: id.clone(), text });
            }
            entry
        }
        Err(e) => return Ok(Err((files_verdict(&e), e.to_string()))),
    };
    if let Some(next) = bundle(library, &entry, &probe.json, segments.as_ref(), &plan, stop, id, emit) {
        entry = next;
    } else if !plan.bundles() && config.settings.embed_subtitles && !plan.audio_only {
        embed_subtitles(library, &entry, id, emit);
    }
    // The channel's pictures, once: one listing (first entry only) names them. Never fails the download.
    if let Some(dir) = first_of_channel.filter(|d| !library.has_channel_art(d, tubekeep_files::ChannelArt::Poster))
        && let Some(channel) = info.channel_id.youtube()
        && art_tried.insert(channel.to_string())
    {
        let listing = sources.list(&format!("{}/videos", tubekeep_ytdlp::channel_url(&channel)), Some(1));
        *last_asked = Some(std::time::Instant::now());
        match listing {
            Ok(listing) => {
                for text in channel_pictures(library, sources, &dir, &listing) {
                    emit(Event::Note { id: id.clone(), text });
                }
            }
            Err(e) => emit(Event::Note { id: id.clone(), text: format!("channel pictures: {e}") }),
        }
    }
    // The work directory is only scratch now; failing to remove it is worth a note, not a failure.
    if let Err(e) = std::fs::remove_dir_all(&work) {
        emit(Event::Note { id: id.clone(), text: format!("could not remove {}: {e}", work.display()) });
    }

    let path = entry.media_rel_path().unwrap_or_default();
    stage(emit, Stage::Index, path.clone());
    store.upsert(&entry)?;
    store.queue_remove(id)?;
    // What the file holds, into the index now (the watch page's File panel then needs no ffprobe). A failure is
    // only logged: the index pass reads what is missing again.
    if let Err(e) = media_info(store, &library.root, id, &path) {
        eprintln!("[download] {id}: file details not read: {e}");
    }

    if after {
        emit(Event::Note { id: id.clone(), text: format!("up to {} comments come once the downloads are done", s.comments.max) });
    }

    if config.community {
        stage(emit, Stage::Community, "SponsorBlock segments, Return YouTube Dislike votes".into());
        for text in community(store, library, sources, &entry, segments)? {
            emit(Event::Note { id: id.clone(), text });
        }
    }
    // A new download's gaps (refused tracks, translations that come later) wait in the soon lane.
    record_missing(store, &entry, &wanted, &s.comments, tubekeep_store::Turn::Keep, tubekeep_store::Lane::Soon)?;
    Ok(Ok(path))
}

/// A video whose files are all in the library but which the index does not know: the process died after the files
/// were moved and before the row was written (a power cut or a kill during the rewrite of a big file). It is
/// indexed as it is; downloading it again would only end in "already exists". What the rewrite puts inside the
/// file, File updates does later. `None`: nothing to adopt, download it.
fn adopt(
    store: &Store,
    library: &Library,
    config: &Config,
    item: &QueueItem,
    info: &tubekeep_ytdlp::VideoInfo,
    plan: &DownloadPlan,
    emit: &mut dyn FnMut(Event),
) -> Result<Option<String>, JobError> {
    let id = &item.id;
    if store.contains(id)? {
        return Ok(None);
    }
    let Ok(dir) = library.channel_dir_for(&info.channel_id, &info.channel_name) else { return Ok(None) };
    let Some(Ok((entry, _))) = library.stem_in(&dir, id).map(|stem| library.read_one(&dir, &stem)) else { return Ok(None) };
    // The media file is moved last: without it the files are not complete, and the download goes on.
    let Some(path) = entry.media_rel_path() else { return Ok(None) };
    emit(Event::Stage { id: id.clone(), stage: Stage::Index, detail: path.clone() });
    emit(Event::Note { id: id.clone(), text: "already downloaded before an interruption: indexed, not downloaded again".into() });
    store.upsert(&entry)?;
    store.queue_remove(id)?;
    if let Err(e) = media_info(store, &library.root, id, &path) {
        eprintln!("[download] {id}: file details not read: {e}");
    }
    record_missing(
        store,
        &entry,
        &plan.wanted_tracks(),
        &config.settings.comments,
        tubekeep_store::Turn::Keep,
        tubekeep_store::Lane::Soon,
    )?;
    let _ = std::fs::remove_dir_all(config.work_root.join(id.as_str()));
    Ok(Some(path))
}

/// The one rewrite after a download (yt-dlp only merges): the subtitles, tags, cover, info.json and chapters
/// (YouTube's, with SponsorBlock's segments cut in) go into the file in a single ffmpeg pass, with its progress.
/// Instead of yt-dlp's steps and the subtitle embed, each of which rewrote the whole file. Never fails the
/// download: the file stays as yt-dlp left it, and File updates tries again. Returns the entry when it changed.
#[allow(clippy::too_many_arguments)] // the run's parts, as for `one`
fn bundle(
    library: &Library,
    entry: &Entry,
    info_json: &serde_json::Value,
    segments: Option<&Result<Vec<Segment>, NetError>>,
    plan: &DownloadPlan,
    stop: &Stop,
    id: &YtVideoId,
    emit: &mut dyn FnMut(Event),
) -> Option<Entry> {
    use tubekeep_files::chapters;
    let ext = entry.media_ext.clone()?;
    if !chapters::takes_chapters(&ext) || !plan.bundles() {
        return None;
    }
    let s = &plan.settings;
    let youtube = tubekeep_files::player::timeline(info_json).chapters;
    let spans = match segments {
        Some(Ok(segs)) => chapters::sponsor_spans(segs.iter().map(|s| (s.category, s.start_s, s.end_s))),
        _ => Vec::new(),
    };
    let duration = entry.info.duration_seconds.map_or(0.0, |d| d as f64);
    let chapters = if spans.is_empty() { youtube } else { chapters::merge(&youtube, &spans, duration) };
    if let Err(e) = library.write_edl(&entry.channel_dir, &entry.stem, &spans) {
        emit(Event::Note { id: id.clone(), text: format!("SponsorBlock skip list not written: {e}") });
    }
    let target = chapters::target_ext(&ext, s.container);
    let cplan = chapters::Plan { ext: target, chapters, subtitles: s.embed_subtitles, metadata: s.embed_metadata };
    let what: Vec<&str> = [
        (s.embed_subtitles && entry.subtitles.iter().any(|t| t.lang != "live_chat"), "subtitles"),
        (s.embed_metadata, "title, tags, cover"),
        (cplan.chapters.len() > 1, "chapters"),
    ]
    .into_iter()
    .filter_map(|(on, w)| on.then_some(w))
    .collect();
    if what.is_empty() {
        return None;
    }
    emit(Event::Stage {
        id: id.clone(),
        stage: Stage::Files,
        detail: format!("Putting the {} into the file (one pass: the whole file is written once)…", what.join(", ")),
    });
    let started = std::time::Instant::now();
    let mut last = started;
    let mut progress = |written: u64, total: u64| {
        let now = std::time::Instant::now();
        let secs = now.duration_since(started).as_secs_f64().max(0.001);
        let speed = written as f64 / secs;
        if now.duration_since(last) >= Duration::from_millis(500) {
            last = now;
            emit(Event::Progress {
                id: id.clone(),
                fraction: (total > 0).then(|| (written as f64 / total as f64).min(0.99)),
                downloaded_bytes: written,
                total_bytes: Some(total),
                part: tubekeep_ytdlp::Part::Other,
                stream: None,
                speed: Some(speed),
                eta_seconds: (speed > 1.0).then(|| (total.saturating_sub(written) as f64 / speed) as u64),
            });
        }
        !stop.requested()
    };
    // Downloads come first on this disk: no idle priority here (File updates uses it).
    match library.conform(entry, &cplan, chapters::Gentle::full(), 0, &mut progress) {
        Ok(new_ext) => {
            let mut next = entry.clone();
            next.media_ext = Some(new_ext);
            Some(next)
        }
        // The sidecars hold all of it: worth a note, never a failed download.
        Err(e) => {
            emit(Event::Note { id: id.clone(), text: format!("not put inside the file ({e}); File updates tries again") });
            None
        }
    }
}

/// The subtitles put inside a file yt-dlp made (MP4: tubekeep's one pass is for MKV). A note on failure only.
fn embed_subtitles(library: &Library, entry: &Entry, id: &YtVideoId, emit: &mut dyn FnMut(Event)) {
    emit(Event::Stage {
        id: id.clone(),
        stage: Stage::Files,
        detail: "Putting the subtitles into the file (the whole file is rewritten)…".into(),
    });
    if let Err(e) = library.embed_subtitles(entry) {
        // The sidecars hold the same subtitles: worth a note, never a failed download.
        emit(Event::Note { id: id.clone(), text: format!("subtitles not embedded: {e}") });
    }
}

/// Whether [`comments_for`] would ask YouTube for this video (filed, without comments, comments wanted).
pub fn comments_wanted(store: &Store, library: &Library, config: &Config, id: &YtVideoId) -> bool {
    config.settings.comments.max > 0
        && matches!(store.location(id), Ok(Some((dir, stem))) if library.read_one(&dir, &stem).is_ok_and(|(e, _)| !e.has_comments))
}

/// Comments for a video already filed (Settings → Comments "after the video is filed"): asked once the downloads
/// are done, so they never hold up the next video. Whatever happens is a note; the gap stays recorded for the
/// refresh otherwise.
pub fn comments_for(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    config: &Config,
    id: &YtVideoId,
    emit: &mut dyn FnMut(Event),
) -> Result<Option<RunEnd>, JobError> {
    let s = &config.settings;
    let Some((dir, stem)) = store.location(id)? else { return Ok(None) };
    let Ok((entry, _)) = library.read_one(&dir, &stem) else { return Ok(None) };
    if entry.has_comments || s.comments.max == 0 {
        return Ok(None);
    }
    emit(Event::ItemStarted { id: id.clone(), title: entry.info.title.clone() });
    emit(Event::Described { id: id.clone(), title: entry.info.title.clone(), channel: entry.info.channel_name.clone() });
    emit(Event::Stage { id: id.clone(), stage: Stage::Index, detail: format!("reading up to {} comments", s.comments.max) });
    let pass = CommentPass { limits: &s.comments, cap: s.comments.max, known: entry.info.comment_count };
    match sources.metadata(id, Some(pass)) {
        Ok(mut fetched) => {
            let comments = tubekeep_files::comments::from_info(fetched.json.as_object_mut().and_then(|o| o.remove("comments")));
            match library.merge_comments(&entry, comments, unix_now(), &now_rfc3339()) {
                Ok((next, m)) => {
                    store.upsert(&next)?;
                    emit(Event::Note { id: id.clone(), text: format!("comments: {} kept", m.before + m.added) });
                    // The comment gap the download recorded is filled; its subtitle gaps stay.
                    let gap = store.missing(id)?;
                    let comments = missing_of(&next, &[], &s.comments).comments;
                    store.missing_set(
                        id,
                        &tubekeep_store::Missing { comments, ..gap },
                        unix_now(),
                        tubekeep_store::Turn::Keep,
                        tubekeep_store::Lane::Soon,
                    )?;
                }
                Err(e) => emit(Event::Note { id: id.clone(), text: format!("comments not saved: {e}") }),
            }
        }
        Err(e) => {
            emit(Event::Note { id: id.clone(), text: format!("comments not read ({e}); a later refresh brings them") });
            // YouTube pushing back (a rate limit, its bot check) or a setup problem ends the comments, as it would a
            // run: asking again for the next video would only make it worse.
            if let Verdict::Stop(end) | Verdict::WaitAndStop { end, .. } = decide(&e, 0, unix_now(), config.max_attempts) {
                return Ok(Some(end));
            }
        }
    }
    Ok(None)
}

/// Runs the download of `plan` into `work`, reporting progress. A caption file refused (YouTube rate-limits those
/// first): the video is fetched without subtitles, and the refresh adds the missing tracks later.
fn fetch_media(
    sources: &dyn Sources,
    plan: &mut DownloadPlan,
    work: &std::path::Path,
    stop: &Stop,
    id: &YtVideoId,
    emit: &mut dyn FnMut(Event),
) -> Result<(), YtError> {
    let mut skipped = None;
    let done = {
        let mut last = std::time::Instant::now() - Duration::from_secs(1);
        let mut on_progress = |p: Progress| {
            if p.status == tubekeep_ytdlp::SLEEPING {
                let why = match p.note.as_deref() {
                    Some(n) if n.contains("required by the site") => "YouTube asks for a wait before the stream".to_owned(),
                    _ => "the pause between two subtitle files, so YouTube is not hurried".to_owned(),
                };
                emit(Event::Wait { id: id.clone(), seconds: p.eta_seconds.unwrap_or(0) as f64, why });
                return;
            }
            if let Some(step) = p.step_text() {
                if p.status == "started" {
                    emit(Event::Stage { id: id.clone(), stage: Stage::Files, detail: format!("{step}…") });
                }
                if p.status != tubekeep_ytdlp::STEP_RUNNING {
                    return;
                }
            }
            if last.elapsed() >= Duration::from_millis(250) || p.status == "finished" {
                last = std::time::Instant::now();
                emit(Event::Progress {
                    id: id.clone(),
                    fraction: p.fraction(),
                    downloaded_bytes: p.downloaded_bytes,
                    total_bytes: p.total_bytes,
                    part: p.part(),
                    stream: p.stream.clone(),
                    speed: p.speed,
                    eta_seconds: p.eta_seconds,
                });
            }
        };
        loop {
            match sources.download(plan, work, &|| stop.requested(), &mut on_progress) {
                Err(YtError::Subtitles(why)) if skipped.is_none() && !(plan.manual_langs.is_empty() && plan.auto_langs.is_empty()) => {
                    skipped = Some(why);
                    plan.manual_langs.clear();
                    plan.auto_langs.clear();
                }
                r => break r,
            }
        }
    };
    if let Some(why) = skipped {
        emit(Event::Note {
            id: id.clone(),
            text: format!("subtitles skipped for now ({why}); the video was downloaded without them and a later refresh adds them"),
        });
    }
    done
}

/// A queued replacement ([`QueueItem::replace_height`]): the kept video's media file downloaded again, at most
/// `height` (the smaller side), and swapped in; every sidecar stays. No subtitles, comments or community data
/// are asked for: the video has them already.
#[allow(clippy::too_many_arguments)] // the run's parts, as for `one`
fn replace_one(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    config: &Config,
    stop: &Stop,
    item: &QueueItem,
    probe: &tubekeep_ytdlp::Probe,
    height: u32,
    (dir, stem): (&str, &str),
    emit: &mut dyn FnMut(Event),
) -> Result<Result<String, (Verdict, String)>, JobError> {
    let id = &item.id;
    let entry = match library.read_one(dir, stem) {
        Ok((e, _)) => e,
        Err(e) => return Ok(Err((files_verdict(&e), e.to_string()))),
    };
    let before = entry.media_rel_path().and_then(|rel| media_info(store, &library.root, id, &rel).ok());
    let mut plan = DownloadPlan::new(id, &probe.info, config.settings.clone()).capped_at(height);
    plan.manual_langs.clear();
    plan.auto_langs.clear();
    plan.translated_langs.clear();
    plan.settings.comments.max = 0;
    let work = config.work_root.join(id.as_str());
    let saved = work.join(format!("{id}.{}", tubekeep_files::PROBE_JSON));
    if std::fs::create_dir_all(&work).and_then(|()| std::fs::write(&saved, serde_json::to_vec(&probe.json).unwrap_or_default())).is_ok() {
        plan.info_json = Some(saved);
    }
    emit(Event::Stage { id: id.clone(), stage: Stage::Download, detail: format!("a new file at most {height}p, into {}", work.display()) });
    if let Err(e) = fetch_media(sources, &mut plan, &work, stop, id, emit) {
        return Ok(Err((decide(&e, item.attempts, unix_now(), config.max_attempts), e.to_string())));
    }
    // The segments already stored (File updates makes its chapters from the same ones): nothing new is asked.
    let stored = store.sponsorblock_get(id).ok().flatten().and_then(|(_, json)| serde_json::from_str::<Vec<Segment>>(&json).ok());
    let segments = stored.map(Ok);
    emit(Event::Stage { id: id.clone(), stage: Stage::Files, detail: "putting the new file in place of the old one".into() });
    let next = match library.replace_media(&entry, &work) {
        Ok(e) => e,
        Err(e) => return Ok(Err((files_verdict(&e), e.to_string()))),
    };
    let bundled = bundle(library, &next, &probe.json, segments.as_ref(), &plan, stop, id, emit);
    if bundled.is_none() && !plan.bundles() && config.settings.embed_subtitles && !plan.audio_only {
        embed_subtitles(library, &next, id, emit);
    }
    let next = bundled.unwrap_or(next);
    let _ = std::fs::remove_dir_all(&work);
    let path = next.media_rel_path().unwrap_or_default();
    emit(Event::Stage { id: id.clone(), stage: Stage::Index, detail: path.clone() });
    store.upsert(&next)?;
    store.queue_remove(id)?;
    let after = media_info(store, &library.root, id, &path);
    let size = |json: &str| serde_json::from_str::<serde_json::Value>(json).ok().map(|m| file_words(&m));
    emit(Event::Note {
        id: id.clone(),
        text: format!(
            "file replaced: {} → {}",
            before.as_deref().and_then(size).unwrap_or_else(|| "the old file".into()),
            after.as_deref().ok().and_then(size).unwrap_or_else(|| "the new file".into())
        ),
    });
    Ok(Ok(path))
}

/// "1440p AV1, 3.1 GiB" for a note, from a stored file reading.
fn file_words(m: &serde_json::Value) -> String {
    let n = |v: &serde_json::Value, k: &str| v.get(k).and_then(serde_json::Value::as_u64).unwrap_or(0);
    let v = m.pointer("/video/0").map_or(String::new(), |v| {
        let codec = v.get("codec").and_then(serde_json::Value::as_str).unwrap_or("").to_uppercase();
        format!("{}p {codec}, ", n(v, "width").min(n(v, "height")))
    });
    format!("{v}{:.1} GiB", n(m, "size_bytes") as f64 / f64::from(1u32 << 30))
}

/// The settings the "missing" gaps depend on, as one string: when it changes (a language added), every video's
/// gap is worked out again ([`reconcile_missing`]).
pub fn missing_fingerprint(s: &tubekeep_core::DownloadSettings) -> String {
    format!(
        "subs={:?};auto={:?};orig={};comments={}",
        s.subtitle_langs,
        s.auto_caption_langs,
        s.auto_captions_original_language,
        s.comments.max > 0
    )
}

/// What each video in the library lacks of what the settings want, worked out from its saved info.json (the tracks
/// YouTube offered when it was downloaded or last refreshed) by the same rule as a download: the "missing" group
/// then covers videos from before it existed, and every video after a settings change. Reads files only, never
/// YouTube. `progress(done, total)` now and then. Returns (videos read, videos with a gap).
/// Videos downloaded within this many days whose gap the library-wide pass finds lost a fetch lately (tubekeep
/// asked and YouTube refused): their gaps go in the soon lane, older videos' in the slow one.
const RECENT_DAYS: i64 = 30;

pub fn reconcile_missing(
    store: &Store,
    library: &Library,
    settings: &tubekeep_core::DownloadSettings,
    progress: &dyn Fn(usize, usize),
) -> Result<(usize, usize), JobError> {
    let candidates = store.refresh_candidates()?;
    let ids: Vec<(YtVideoId, tubekeep_store::Lane)> = candidates
        .into_iter()
        .map(|c| {
            let added = c.added_at.parse::<jiff::Timestamp>().map(|t| t.as_second()).unwrap_or(0);
            let recent = unix_now() - added < RECENT_DAYS * 86_400;
            (c.id, if recent { tubekeep_store::Lane::Soon } else { tubekeep_store::Lane::Slow })
        })
        .collect();
    let (mut read, mut gaps) = (0, 0);
    for (i, (id, lane)) in ids.iter().enumerate() {
        if let Some((dir, stem)) = store.location(id)?
            && let Ok((entry, _)) = library.read_one(&dir, &stem)
        {
            let wanted = DownloadPlan::new(id, &entry.info, settings.clone()).wanted_tracks();
            let m = record_missing(store, &entry, &wanted, &settings.comments, tubekeep_store::Turn::Keep, *lane)?;
            gaps += usize::from(!m.is_empty());
            read += 1;
        }
        if (i + 1) % 100 == 0 || i + 1 == ids.len() {
            progress(i + 1, ids.len());
        }
    }
    Ok((read, gaps))
}

/// Records what `entry` lacks of the `wanted` subtitle tracks (stored labels) and of its comments, for the
/// refresh's "missing" group; an entry that lacks nothing leaves that group. `turn`: see [`tubekeep_store::Turn`].
pub(crate) fn record_missing(
    store: &Store,
    entry: &Entry,
    wanted: &[String],
    limits: &tubekeep_core::CommentLimits,
    turn: tubekeep_store::Turn,
    lane: tubekeep_store::Lane,
) -> Result<tubekeep_store::Missing, JobError> {
    let m = missing_of(entry, wanted, limits);
    store.missing_set(&entry.info.id, &m, unix_now(), turn, lane)?;
    Ok(m)
}

/// What `entry` lacks: wanted tracks not stored, and comments when the settings want some, YouTube shows some and
/// none are kept. A video gone from YouTube lacks nothing it could still get.
fn missing_of(entry: &Entry, wanted: &[String], limits: &tubekeep_core::CommentLimits) -> tubekeep_store::Missing {
    if entry.availability().is_gone() {
        return tubekeep_store::Missing::default();
    }
    let stored: Vec<String> = entry.subtitles.iter().map(tubekeep_files::SubtitleFile::label).collect();
    tubekeep_store::Missing {
        tracks: wanted.iter().filter(|w| !stored.contains(w)).cloned().collect(),
        comments: limits.max > 0 && entry.info.comment_count.unwrap_or(0) > 0 && !entry.has_comments,
    }
}

/// What the media file of `id` (at `rel` under `root`) holds, from the index when it was read from this very file
/// (same path, same size), else read with ffprobe and kept. The JSON of [`tubekeep_files::mediainfo::MediaInfo`].
pub fn media_info(store: &Store, root: &std::path::Path, id: &VideoId, rel: &str) -> Result<String, String> {
    let size = media_size(root, rel)?;
    if let Some(json) = media_info_kept(store, id, rel, size) {
        return Ok(json);
    }
    let (row, sum) = media_info_read(root, rel, size)?;
    store.media_info_put(id, &row, &sum, &now_rfc3339()).map_err(|e| e.to_string())?;
    Ok(row.info)
}

/// The media file's size: what says whether a kept reading is of this very file.
pub fn media_size(root: &std::path::Path, rel: &str) -> Result<u64, String> {
    let path = root.join(rel);
    Ok(std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?.len())
}

/// The kept reading, when it is of this file (same path, same size).
pub fn media_info_kept(store: &Store, id: &VideoId, rel: &str, size: u64) -> Option<String> {
    store.media_info(id).ok().flatten().filter(|row| row.rel == rel && row.size_bytes == size).map(|row| row.info)
}

/// ffprobe on the file, as a row to keep: no index needed (a caller with a connection pool reads it first and
/// keeps it after, so no connection waits on ffprobe).
pub fn media_info_read(
    root: &std::path::Path,
    rel: &str,
    size: u64,
) -> Result<(tubekeep_store::MediaInfoRow, tubekeep_store::MediaSummary), String> {
    let info = tubekeep_files::mediainfo::read(&root.join(rel))?;
    let json = serde_json::to_string(&info).map_err(|e| e.to_string())?;
    let sum = tubekeep_store::MediaSummary {
        container: info.container.clone(),
        vcodec: info.video.first().map(|v| v.codec.clone()),
        height: info.video.first().map(|v| v.height),
        acodec: info.audio.first().map(|a| a.codec.clone()),
    };
    Ok((tubekeep_store::MediaInfoRow { rel: rel.to_owned(), size_bytes: size, info: json }, sum))
}

/// Reads the details of every media file the index has none of (or only of an older file), newest first, one
/// file at a time; `progress(done, total)` after each. Returns how many were read and the files that failed.
pub fn backfill_media_info(
    store: &Store,
    root: &std::path::Path,
    stop: &dyn Fn() -> bool,
    progress: &dyn Fn(usize, usize),
) -> Result<(usize, Vec<String>), String> {
    let missing = store.media_info_missing().map_err(|e| e.to_string())?;
    let (mut read, mut failed) = (0, Vec::new());
    for (i, (id, rel)) in missing.iter().enumerate() {
        if stop() {
            break;
        }
        let Ok(vid) = id.parse::<VideoId>() else { continue };
        // The index names a file that is gone, while the same name with another extension is there (a container
        // change the index missed): follow the file instead of failing on it at every pass.
        let found;
        let rel = match rel.rsplit_once('.') {
            Some((base, _)) if !root.join(rel).exists() => {
                match tubekeep_files::MEDIA_EXTS.iter().find(|e| root.join(format!("{base}.{e}")).is_file()) {
                    Some(ext) => {
                        store.set_media_ext(&vid, ext).map_err(|e| e.to_string())?;
                        found = format!("{base}.{ext}");
                        &found
                    }
                    None => rel,
                }
            }
            _ => rel,
        };
        match media_info(store, root, &vid, rel) {
            Ok(_) => read += 1,
            Err(e) => failed.push(format!("{rel}: {e}")),
        }
        progress(i + 1, missing.len());
    }
    Ok((read, failed))
}

/// The segments as the history compares them.
fn spans(segments: &[Segment]) -> Vec<tubekeep_files::Span> {
    segments.iter().map(|s| tubekeep_files::Span { category: s.category, start_s: s.start_s, end_s: s.end_s }).collect()
}

/// What `<stem>.community.json` holds: the third-party data about a video, as fetched, with the time.
/// Either half may be missing (the service was down, or knows nothing of the video).
#[derive(Debug, Serialize)]
struct CommunityFile<'a> {
    fetched_at: &'a str,
    sponsorblock: Option<&'a [Segment]>,
    votes: Option<&'a Votes>,
}

/// Fetches SponsorBlock and RYD for a video in the library, stores both and writes the sidecar.
/// Returns notes: a community service being down never fails a video. Store errors still propagate.
pub fn community(
    store: &Store,
    library: &Library,
    sources: &dyn Sources,
    entry: &Entry,
    asked: Option<Result<Vec<Segment>, NetError>>,
) -> Result<Vec<String>, JobError> {
    // Nobody there knows the user's own videos.
    let Some(id) = entry.info.id.youtube() else { return Ok(Vec::new()) };
    let id = &id;
    let now = now_rfc3339();
    let mut notes = Vec::new();
    let segments = match asked.unwrap_or_else(|| sources.sponsorblock(id)) {
        Ok(s) => {
            // The list before this one, if SponsorBlock was asked before: what changed goes in the history.
            let before = store.sponsorblock_get(id)?.and_then(|(_, json)| serde_json::from_str::<Vec<Segment>>(&json).ok());
            store.sponsorblock_put(id, &now, &serde_json::to_string(&s).unwrap_or_else(|_| "[]".into()))?;
            if let Some(before) = before {
                match library.record_sponsorblock(entry, &now, &spans(&before), &spans(&s)) {
                    Ok(Some(next)) => {
                        store.upsert(&next)?;
                        if let Some(c) = next.history.last().and_then(|l| l.changes.sponsorblock.as_ref()) {
                            notes.push(format!("SponsorBlock segments changed: {} new, {} gone", c.added.len(), c.removed.len()));
                        }
                    }
                    Ok(None) => {}
                    Err(e) => notes.push(format!("could not record the SponsorBlock change in the history: {e}")),
                }
            }
            Some(s)
        }
        Err(e) => {
            notes.push(format!("SponsorBlock: {e} (tried again by the refresh job)"));
            None
        }
    };
    let votes = match sources.votes(id) {
        Ok(Some(v)) => {
            store.votes_put(id, &StoredVotes { fetched_at: now.clone(), likes: v.likes, dislikes: v.dislikes, rating: v.rating })?;
            Some(v)
        }
        Ok(None) => None,
        Err(e) => {
            notes.push(format!("Return YouTube Dislike: {e}"));
            None
        }
    };
    if segments.is_some() || votes.is_some() {
        let file = CommunityFile { fetched_at: &now, sponsorblock: segments.as_deref(), votes: votes.as_ref() };
        let bytes = serde_json::to_vec_pretty(&file).unwrap_or_default();
        if let Err(e) = library.write_sidecar(entry, ".community.json", &bytes) {
            notes.push(format!("could not write the community sidecar: {e}"));
        }
    }
    Ok(notes)
}

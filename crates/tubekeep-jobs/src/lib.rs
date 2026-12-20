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
use tubekeep_core::{Availability, DownloadSettings, VideoId};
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
pub use refresh::{Reason, Schedule, due, refresh};
pub use scan::{Found, Resolved, playlist_url, resolve, scan, tab_url};
pub use transcripts::{TranscriptReport, index_transcripts};

#[cfg(test)]
mod tests;

/// Everything the runner fetches from outside. The real one is [`Live`]; tests use a fake, so the
/// queue logic is tested without YouTube.
pub trait Sources {
    /// The metadata before a download; with `comments`, the comments too (the download then reads them from it).
    fn probe(&self, id: &VideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError>;
    fn download(
        &self,
        plan: &DownloadPlan,
        work: &Path,
        cancelled: &dyn Fn() -> bool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<(), YtError>;
    /// Only the plan's subtitle tracks, into `work` (a refresh filling gaps).
    fn subtitles(&self, plan: &DownloadPlan, work: &Path) -> Result<(), YtError>;
    fn sponsorblock(&self, id: &VideoId) -> Result<Vec<Segment>, NetError>;
    fn votes(&self, id: &VideoId) -> Result<Option<Votes>, NetError>;
    /// Metadata only, for a refresh (no format may fail it); with `comments`, also a comment pass (the JSON
    /// then carries a `comments` array).
    fn metadata(&self, id: &VideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError>;
    /// The image at a thumbnail URL; `None` when the server has none.
    fn thumbnail(&self, url: &str) -> Result<Option<Vec<u8>>, NetError>;
    /// Title and channel from YouTube's oEmbed (a name for a queued video before its probe). Fakes need not.
    fn oembed(&self, _id: &VideoId) -> Result<Option<(String, String)>, NetError> {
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
    fn probe(&self, id: &VideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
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
    fn sponsorblock(&self, id: &VideoId) -> Result<Vec<Segment>, NetError> {
        tubekeep_net::fetch_sponsorblock(id)
    }
    fn votes(&self, id: &VideoId) -> Result<Option<Votes>, NetError> {
        tubekeep_net::fetch_ryd(id)
    }
    fn metadata(&self, id: &VideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
        self.ytdlp.probe_metadata(id, comments)
    }
    fn thumbnail(&self, url: &str) -> Result<Option<Vec<u8>>, NetError> {
        tubekeep_net::fetch_thumbnail(url)
    }
    fn oembed(&self, id: &VideoId) -> Result<Option<(String, String)>, NetError> {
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
        id: VideoId,
        title: String,
    },
    /// The metadata arrived: the title and channel (a video queued by id alone had neither).
    Described {
        id: VideoId,
        title: String,
        channel: String,
    },
    Stage {
        id: VideoId,
        stage: Stage,
        detail: String,
    },
    /// At most a few per second (throttled here, so no consumer has to).
    Progress {
        id: VideoId,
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
        id: VideoId,
        text: String,
    },
    ItemDone {
        id: VideoId,
        path: String,
    },
    /// Held back after a transient error; the run goes on with other videos.
    ItemWaiting {
        id: VideoId,
        until: i64,
        error: String,
    },
    /// Failed for good until a human retries (gone from YouTube, needs cookies, out of attempts).
    ItemFailed {
        id: VideoId,
        error: String,
    },
    /// The pause between two videos.
    Pause {
        seconds: f64,
    },
    /// A refresh got its answer and wrote it; `changed` names the fields (empty: nothing new).
    Refreshed {
        id: VideoId,
        changed: Vec<String>,
    },
    /// YouTube said the video is gone; it is looked at again after `recheck_after` before that is believed.
    Suspect {
        id: VideoId,
        availability: Availability,
        recheck_after: i64,
    },
    /// A refresh could not get an answer this time; nothing was written and the video stays due.
    Skipped {
        id: VideoId,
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
    /// For a scan, `done` counts the videos queued and `failed` the subscriptions that could not be listed.
    RunFinished {
        end: RunEnd,
        done: usize,
        failed: usize,
        waiting: usize,
    },
}

/// Why a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    let end = loop {
        if stop.requested() {
            break RunEnd::Stopped;
        }
        let Some(item) = store.queue_next(unix_now())? else { break RunEnd::Drained };
        if !first {
            let pause = jitter.pause(config.pause);
            emit(Event::Pause { seconds: pause.as_secs_f64() });
            if stop.sleep(pause) {
                break RunEnd::Stopped;
            }
        }
        first = false;
        let id = item.id.clone();
        emit(Event::ItemStarted { id: id.clone(), title: item.title.clone() });
        let verdict = match one(store, library, sources, config, stop, &item, &mut art_tried, emit)? {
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
        if name.parse::<VideoId>().is_err() || waiting.contains(&name) || !d.file_type().is_ok_and(|t| t.is_dir()) {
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
    emit: &mut dyn FnMut(Event),
) -> Result<Result<String, (Verdict, String)>, JobError> {
    let id = &item.id;
    let stage = |emit: &mut dyn FnMut(Event), stage: Stage, detail: String| emit(Event::Stage { id: id.clone(), stage, detail });
    let yt_fail = |e: YtError| (decide(&e, item.attempts, unix_now(), config.max_attempts), e.to_string());

    // Comments come with the probe (the download then runs from the probe's JSON, one page load per video), or,
    // when the settings say so, in a call of their own once the video is filed (TubeArchivist's way).
    let s = &config.settings;
    let after = s.comments.max > 0 && s.comments.when == tubekeep_core::CommentTiming::AfterFiling;
    let pass = (s.comments.max > 0 && !after).then_some(CommentPass { limits: &s.comments, cap: s.comments.max, known: None });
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
    let mut plan = DownloadPlan::new(info, config.settings.clone());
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
    let mut last = std::time::Instant::now() - Duration::from_secs(1);
    let mut on_progress = |p: Progress| {
        if let Some(step) = p.step_text() {
            if p.status == "started" {
                emit(Event::Stage { id: id.clone(), stage: Stage::Files, detail: format!("{step}…") });
            }
            return;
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
    // A caption file refused (YouTube rate-limits those first): keep the video, without subtitles; the refresh
    // adds the missing tracks later (it fetches every track the settings want and the video lacks).
    let mut skipped = None;
    let done = loop {
        match sources.download(&plan, &work, &|| stop.requested(), &mut on_progress) {
            Err(YtError::Subtitles(why)) if skipped.is_none() && !(plan.manual_langs.is_empty() && plan.auto_langs.is_empty()) => {
                skipped = Some(why);
                plan.manual_langs.clear();
                plan.auto_langs.clear();
            }
            r => break r,
        }
    };
    if let Some(why) = skipped {
        emit(Event::Note {
            id: id.clone(),
            text: format!("subtitles skipped for now ({why}); the video was downloaded without them and a later refresh adds them"),
        });
    }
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
    if config.settings.embed_subtitles && !plan.audio_only {
        stage(emit, Stage::Files, "putting the subtitles inside the video file".into());
        match library.embed_subtitles(&entry) {
            Ok(_) => {}
            // The sidecars hold the same subtitles: worth a note, never a failed download.
            Err(e) => emit(Event::Note { id: id.clone(), text: format!("subtitles not embedded: {e}") }),
        }
    }
    // The channel's pictures, once: one listing (first entry only) names them. Never fails the download.
    if let Some(dir) = first_of_channel.filter(|d| !library.has_channel_art(d, tubekeep_files::ChannelArt::Poster))
        && art_tried.insert(info.channel_id.to_string())
    {
        match sources.list(&format!("{}/videos", tubekeep_ytdlp::channel_url(&info.channel_id)), Some(1)) {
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

    if after && !stop.requested() {
        stage(emit, Stage::Index, format!("reading up to {} comments", s.comments.max));
        let pass = CommentPass { limits: &s.comments, cap: s.comments.max, known: info.comment_count };
        // The video is filed: whatever happens here is a note, never a failed download.
        match sources.metadata(id, Some(pass)) {
            Ok(mut fetched) => {
                let comments = tubekeep_files::comments::from_info(fetched.json.as_object_mut().and_then(|o| o.remove("comments")));
                match library.merge_comments(&entry, comments, unix_now(), &now_rfc3339()) {
                    Ok((next, m)) => {
                        store.upsert(&next)?;
                        entry = next;
                        emit(Event::Note { id: id.clone(), text: format!("comments: {} kept", m.before + m.added) });
                    }
                    Err(e) => emit(Event::Note { id: id.clone(), text: format!("comments not saved: {e}") }),
                }
            }
            Err(e) => emit(Event::Note {
                id: id.clone(),
                text: format!("comments not read ({e}); the video is kept, and the deeper pass at a later refresh brings them"),
            }),
        }
    }

    if config.community {
        stage(emit, Stage::Community, "SponsorBlock segments, Return YouTube Dislike votes".into());
        for text in community(store, library, sources, &entry)? {
            emit(Event::Note { id: id.clone(), text });
        }
    }
    Ok(Ok(path))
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
pub fn community(store: &Store, library: &Library, sources: &dyn Sources, entry: &Entry) -> Result<Vec<String>, JobError> {
    let id = &entry.info.id;
    let now = now_rfc3339();
    let mut notes = Vec::new();
    let segments = match sources.sponsorblock(id) {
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

//! The runner inside the server: one OS thread that runs downloads and refreshes one at a time (the same
//! `tubekeep_jobs` code as the CLI, under the same library lock), publishes every [`Event`] to SSE
//! subscribers, and keeps a [`Status`] snapshot for clients that connect mid-run.
//!
//! Requests that arrive while a task runs are queued and coalesced (ten "run the queue" clicks are one run;
//! refresh ids are merged). A throttle answer from YouTube ([`RunEnd::BackOff`]) blocks new tasks until it
//! expires: TA's rule, a bot wall must never be hammered.

use serde::Serialize;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::broadcast;
use tubekeep_core::YtVideoId;
use tubekeep_files::{Library, now_rfc3339};
use tubekeep_jobs::{Config, Event, RunEnd, RunLock, Sources, Stage, Stop, unix_now};
use tubekeep_store::Store;

/// What the worker can be asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// Drain the download queue.
    Download,
    /// Refresh these videos; empty = whatever the schedule says is due.
    Refresh(Vec<YtVideoId>),
    /// Scan these subscriptions; empty = every active one. With auto-start on, what it queued is downloaded next.
    Scan(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Download,
    Refresh,
    Scan,
    /// The comments of the videos a download filed ("after the video is filed"), once nothing else waits.
    Comments,
}

/// The video being worked on, as far as the events have told.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Current {
    pub id: YtVideoId,
    pub title: String,
    /// The channel's name, once the metadata said.
    pub channel: String,
    pub stage: Option<Stage>,
    /// The stage's own words ("into /work/…", "moving into the library…").
    pub detail: String,
    /// Of the stream being fetched (a merged download fetches video, then audio).
    pub fraction: Option<f64>,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed: Option<f64>,
    pub eta_seconds: Option<u64>,
    pub part: Option<tubekeep_ytdlp::Part>,
    pub stream: Option<tubekeep_ytdlp::Stream>,
    /// Non-fatal notes so far (a subtitle that would not convert, SponsorBlock unreachable…).
    pub notes: Vec<String>,
    /// Unix seconds (fractional): when the video was started.
    pub started_at: f64,
    /// Each stage as it began, in order: with the next one's start (or the end), how long each took.
    pub steps: Vec<Step>,
    /// A wait inside this video (unix seconds, fractional) and why ([`Event::Wait`]).
    pub wait_until: Option<f64>,
    pub wait_why: Option<String>,
}

/// One step of a video, as a stage event announced it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub stage: Stage,
    pub detail: String,
    /// Unix seconds (fractional).
    pub at: f64,
}

/// How many steps a video keeps (a video has about ten).
const STEPS: usize = 40;

fn now_f64() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

impl Current {
    fn new(id: YtVideoId, title: String) -> Self {
        Current {
            id,
            title,
            channel: String::new(),
            stage: None,
            detail: String::new(),
            fraction: None,
            downloaded_bytes: 0,
            total_bytes: None,
            speed: None,
            eta_seconds: None,
            part: None,
            stream: None,
            notes: Vec::new(),
            started_at: now_f64(),
            steps: Vec::new(),
            wait_until: None,
            wait_why: None,
        }
    }
}

/// The counts of the run in progress, or of the last one once it ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RunCount {
    /// What the run set out to do (the queue's length when it started).
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    /// Held back after a transient error; tried again later.
    pub waiting: usize,
}

/// How one video of a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Failed,
    Waiting,
}

/// A video a run finished with, newest first in [`Status::recent`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finished {
    pub id: YtVideoId,
    pub title: String,
    pub outcome: Outcome,
    /// The error (failed, waiting) or where the file went (done).
    pub text: String,
    pub notes: Vec<String>,
    /// Unix seconds.
    pub at: i64,
    /// For waiting: when it is tried again (unix seconds).
    pub until: Option<i64>,
    /// When it was started and when it ended (unix seconds, fractional), and its steps ([`Current::steps`]).
    pub started_at: Option<f64>,
    pub ended_at: f64,
    pub steps: Vec<Step>,
}

/// How many finished videos the snapshot keeps.
const RECENT: usize = 10;

/// A snapshot for `GET /api/v1/tasks` and the first SSE message.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Status {
    pub running: Option<TaskKind>,
    /// Tasks waiting behind the running one.
    pub queued: usize,
    pub current: Option<Current>,
    pub last_end: Option<RunEnd>,
    /// Unix seconds: when `last_end` happened (the UI says "2 hours ago").
    pub last_end_at: Option<i64>,
    /// Which task that was.
    pub last_end_task: Option<TaskKind>,
    /// Unix seconds: no task starts before this (YouTube throttled the last run).
    pub blocked_until: Option<i64>,
    /// The last problem outside a run (lock held by the CLI, index unreadable…).
    pub problem: Option<String>,
    /// The newest reported problem's number (`GET /api/v1/problems`): the UI's badge counts those it has not seen.
    pub problems_seq: u64,
    pub run: Option<RunCount>,
    /// Unix seconds (fractional): the pause between two videos ends then.
    pub pause_until: Option<f64>,
    /// The last videos a run finished with, newest first (since the server started).
    pub recent: std::collections::VecDeque<Finished>,
    /// The running refresh's numbers, or the last one's (kept across a restart, [`REFRESH_REPORT_KEY`]).
    pub refresh: Option<tubekeep_jobs::RefreshReport>,
}

impl Status {
    /// A video ended: counted, put first in [`Status::recent`] with its notes, no longer current.
    fn finish(&mut self, id: &YtVideoId, outcome: Outcome, text: String, until: Option<i64>) {
        let (title, notes, started_at, steps) = match self.current.take() {
            Some(c) if c.id == *id => (c.title, c.notes, Some(c.started_at), c.steps),
            _ => (String::new(), Vec::new(), None, Vec::new()),
        };
        if let Some(r) = &mut self.run {
            match outcome {
                Outcome::Done => r.done += 1,
                Outcome::Failed => r.failed += 1,
                Outcome::Waiting => r.waiting += 1,
            }
        }
        self.recent.push_front(Finished {
            id: id.clone(),
            title,
            outcome,
            text,
            notes,
            at: unix_now(),
            until,
            started_at,
            ended_at: now_f64(),
            steps,
        });
        self.recent.truncate(RECENT);
    }
}

/// Where the hold-off after a throttle or a bot wall is kept (`meta` table, unix seconds).
pub const HOLDOFF_KEY: &str = "youtube_holdoff_until";
/// The last refresh's [`tubekeep_jobs::RefreshReport`], as JSON.
pub const REFRESH_REPORT_KEY: &str = "refresh_last_report";

/// Whether a task runs now (downloads use the disk: the file updates wait for them).
pub static RUNNER_BUSY: AtomicBool = AtomicBool::new(false);

/// How often tasks waiting out a hold-off look whether it is over (an administrator may lift it).
const HOLDOFF_LOOK: std::time::Duration = std::time::Duration::from_secs(1);

pub struct Worker {
    tx: Mutex<Sender<Task>>,
    stop: Arc<Mutex<Stop>>,
    /// Set once, when the server ends: no further task starts ([`Worker::shutdown`]).
    ending: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    events: broadcast::Sender<Event>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Worker {
    pub fn start(
        library: Library,
        db: PathBuf,
        sources: Arc<dyn Sources + Send + Sync>,
        config: Config,
        upkeep: Arc<crate::upkeep::Upkeep>,
    ) -> Result<Worker, String> {
        let store = Store::open(&db).map_err(|e| format!("{}: {e}", db.display()))?;
        // A hold-off from before the restart still holds.
        let blocked_until = store.meta_get(HOLDOFF_KEY).ok().flatten().and_then(|v| v.parse::<i64>().ok()).filter(|u| *u > unix_now());
        if let Some(u) = blocked_until {
            eprintln!("[runner] YouTube held off until unix time {u} (from before the restart): nothing starts before then");
        }
        let refresh = store.meta_get(REFRESH_REPORT_KEY).ok().flatten().and_then(|v| serde_json::from_str(&v).ok());
        let (tx, rx) = channel();
        let (events, _) = broadcast::channel(256);
        let w = Worker {
            tx: Mutex::new(tx),
            stop: Arc::new(Mutex::new(Stop::new())),
            ending: Arc::default(),
            status: Arc::new(Mutex::new(Status { blocked_until, refresh, ..Status::default() })),
            events: events.clone(),
        };
        let shared = Shared { stop: Arc::clone(&w.stop), ending: Arc::clone(&w.ending), status: Arc::clone(&w.status), events, upkeep };
        std::thread::Builder::new()
            .name("tubekeep-runner".into())
            .spawn(move || shared.thread(&rx, &store, &library, &*sources, &config))
            .map_err(|e| format!("runner thread: {e}"))?;
        Ok(w)
    }

    /// Queues a task. Refused while YouTube's back-off is in force.
    pub fn submit(&self, task: Task) -> Result<(), String> {
        let mut st = lock(&self.status);
        if let Some(until) = st.blocked_until {
            if unix_now() < until {
                let mins = (until - unix_now() + 59) / 60;
                let left = if mins >= 90 { format!("{}h{:02}", mins / 60, mins % 60) } else { format!("{mins} min") };
                return Err(format!(
                    "YouTube pushed back on the last run (a rate limit or its bot check): tubekeep leaves it alone for {left} more"
                ));
            }
            st.blocked_until = None;
        }
        lock(&self.tx).send(task).map_err(|_| "the runner thread has ended".to_owned())?;
        st.queued += 1;
        Ok(())
    }

    /// Ends YouTube's hold-off now (an administrator's choice, or new cookies). Returns whether one was in force.
    /// The caller clears the stored copy ([`HOLDOFF_KEY`]) too, so a restart does not bring it back.
    pub fn lift_holdoff(&self) -> bool {
        lock(&self.status).blocked_until.take().is_some_and(|u| u > unix_now())
    }

    /// Stops the running task (yt-dlp is killed; partial files stay and are resumed next time).
    pub fn stop(&self) {
        lock(&self.stop).request();
    }

    /// Stops the running task and starts no other: the server is ending. Without this, a task waiting behind the
    /// stopped one would start at once and be killed in the middle.
    pub fn shutdown(&self) {
        self.ending.store(true, Ordering::SeqCst);
        self.stop();
    }

    pub fn status(&self) -> Status {
        Status { problems_seq: tubekeep_core::problems::latest(), ..lock(&self.status).clone() }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
}

/// The thread's side of the worker.
struct Shared {
    stop: Arc<Mutex<Stop>>,
    ending: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    events: broadcast::Sender<Event>,
    upkeep: Arc<crate::upkeep::Upkeep>,
}

impl Shared {
    fn thread(&self, rx: &Receiver<Task>, store: &Store, library: &Library, sources: &dyn Sources, config: &Config) {
        let mut backlog: Vec<Task> = Vec::new();
        // Filed videos whose comments come once the runner has nothing else to do.
        let mut comments: std::collections::VecDeque<YtVideoId> = std::collections::VecDeque::new();
        loop {
            if self.ending.load(Ordering::SeqCst) {
                return;
            }
            backlog.extend(rx.try_iter());
            // YouTube pushed back while these waited: they stay waiting until the hold-off is over (or lifted).
            if !backlog.is_empty() && self.held_off() {
                lock(&self.status).queued = backlog.len();
                match rx.recv_timeout(HOLDOFF_LOOK) {
                    Ok(t) => backlog.push(t),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                continue;
            }
            if backlog.is_empty() && !comments.is_empty() {
                self.comments(&mut comments, rx, &mut backlog, store, library, sources, config);
                continue;
            }
            if backlog.is_empty() {
                match rx.recv() {
                    Ok(t) => backlog.push(t),
                    Err(_) => return,
                }
            }
            // Everything queued meanwhile joins: downloads become one run, refresh ids merge.
            let mut tasks = std::mem::take(&mut backlog);
            tasks.extend(rx.try_iter());
            lock(&self.status).queued = 0;
            for task in coalesce(tasks) {
                if self.ending.load(Ordering::SeqCst) {
                    return;
                }
                // The task before this one ended in a hold-off: asking on would be hammering.
                if self.held_off() {
                    backlog.push(task);
                    continue;
                }
                let (queued, filed) = self.after(self.one(&task, store, library, sources, config));
                comments.extend(filed);
                // A scan that queued something starts the downloads when the library says so (TA's auto_start).
                let auto = library.load_settings().map(|s| s.subscriptions.auto_start).unwrap_or(false);
                if matches!(task, Task::Scan(_)) && queued > 0 && auto && lock(&self.status).blocked_until.is_none() {
                    comments.extend(self.after(self.one(&Task::Download, store, library, sources, config)).1);
                }
            }
        }
    }

    /// Whether YouTube's hold-off is in force.
    fn held_off(&self) -> bool {
        lock(&self.status).blocked_until.is_some_and(|u| u > unix_now())
    }

    /// The stop button of a task that starts now: already pressed when the server is ending.
    fn fresh_stop(&self) -> Stop {
        let stop = Stop::new();
        *lock(&self.stop) = stop.clone();
        if self.ending.load(Ordering::SeqCst) {
            stop.request();
        }
        stop
    }

    /// What a task leaves for the comments: nothing when it was stopped, ended by YouTube pushing back or by
    /// something to fix, or failed (the gaps stay recorded; the refresh fills them).
    fn after(&self, (queued, filed, end): (u32, Vec<YtVideoId>, Option<RunEnd>)) -> (u32, Vec<YtVideoId>) {
        let ended_well = matches!(end, Some(RunEnd::Drained)) && !lock(&self.stop).requested();
        (queued, if ended_well { filed } else { Vec::new() })
    }

    /// The comments of filed videos, one video at a time with the runner's pause between two. A task that arrives
    /// meanwhile goes first (into `backlog`): the rest wait for the next quiet moment. Stopped, held off by YouTube
    /// or with the server ending, what is left is not lost: the download recorded the gap, and the refresh fills it.
    #[allow(clippy::too_many_arguments)] // the thread's parts
    fn comments(
        &self,
        ids: &mut std::collections::VecDeque<YtVideoId>,
        rx: &Receiver<Task>,
        backlog: &mut Vec<Task>,
        store: &Store,
        library: &Library,
        sources: &dyn Sources,
        config: &Config,
    ) {
        if self.held_off() {
            ids.clear();
            return;
        }
        let Ok(_held) = RunLock::acquire_patiently(&library.run_lock(), std::time::Duration::from_secs(5)) else {
            ids.clear();
            return;
        };
        let settings = library.load_settings().unwrap_or_default();
        let config = config.clone().with_settings(settings.downloads);
        let stop = self.fresh_stop();
        lock(&self.status).running = Some(TaskKind::Comments);
        RUNNER_BUSY.store(true, Ordering::SeqCst);
        eprintln!("[runner] comments of {} filed videos", ids.len());
        // The runner's pause before each request, the first one too (the last download asked YouTube just now). Cut
        // short by a stop or a new task, which goes first.
        let wait = |backlog: &mut Vec<Task>| -> bool {
            let until = std::time::Instant::now() + config.pause;
            self.publish(Event::Pause { seconds: config.pause.as_secs_f64() });
            loop {
                if stop.requested() {
                    return false;
                }
                let left = until.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return true;
                }
                match rx.recv_timeout(left.min(std::time::Duration::from_millis(250))) {
                    Ok(t) => {
                        backlog.push(t);
                        return false;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    // The server is ending: nothing more to do here.
                    Err(RecvTimeoutError::Disconnected) => return false,
                }
            }
        };
        while !ids.is_empty() {
            // Videos that need no request (comments already there, gone from the library) cost no pause.
            while ids.front().is_some_and(|id| !tubekeep_jobs::comments_wanted(store, library, &config, id)) {
                ids.pop_front();
            }
            if ids.is_empty() {
                break;
            }
            if !wait(backlog) {
                // Stopped (the refresh brings them) or the server ending; a new task keeps them for later.
                if backlog.is_empty() {
                    ids.clear();
                }
                break;
            }
            let Some(id) = ids.pop_front() else { break };
            match tubekeep_jobs::comments_for(store, library, sources, &config, &id, &mut |e| self.publish(e)) {
                Ok(None) => {}
                Ok(Some(end)) => {
                    ids.clear();
                    match &end {
                        RunEnd::BackOff { until, message } => {
                            tubekeep_core::problems::report("runner", format!("comments paused, YouTube is throttling: {message}"), vec![]);
                            lock(&self.status).blocked_until = Some(*until);
                            if let Err(e) = store.meta_set(HOLDOFF_KEY, &until.to_string()) {
                                tubekeep_core::problems::report("runner", format!("the hold-off was not saved: {e}"), vec![]);
                            }
                        }
                        RunEnd::NeedsFix { message } => {
                            tubekeep_core::problems::report("runner", format!("comments stopped: {message}"), vec![]);
                        }
                        RunEnd::Drained | RunEnd::Stopped => {}
                    }
                }
                Err(e) => tubekeep_core::problems::report("runner", format!("comments of {id}: {e}"), vec![]),
            }
            if stop.requested() {
                ids.clear();
            }
        }
        RUNNER_BUSY.store(false, Ordering::SeqCst);
        let mut st = lock(&self.status);
        st.running = None;
        st.current = None;
        st.pause_until = None;
    }

    /// Runs one task; returns how many videos a scan queued (0 for the others), and the videos a download filed
    /// whose comments come afterwards.
    fn one(
        &self,
        task: &Task,
        store: &Store,
        library: &Library,
        sources: &dyn Sources,
        config: &Config,
    ) -> (u32, Vec<YtVideoId>, Option<RunEnd>) {
        let _held = match RunLock::acquire_patiently(&library.run_lock(), std::time::Duration::from_secs(5)) {
            Ok(l) => l,
            Err(e) => {
                tubekeep_core::problems::report("runner", e.to_string(), vec![]);
                lock(&self.status).problem = Some(e.to_string());
                return (0, Vec::new(), None);
            }
        };
        let stop = self.fresh_stop();
        let kind = match task {
            Task::Download => TaskKind::Download,
            Task::Refresh(_) => TaskKind::Refresh,
            Task::Scan(_) => TaskKind::Scan,
        };
        {
            let mut st = lock(&self.status);
            st.running = Some(kind);
            st.problem = None;
        }
        RUNNER_BUSY.store(true, Ordering::SeqCst);
        eprintln!("[runner] {kind:?} started");
        // Settings are read per task, so a change in the UI applies to the next run without a restart.
        let settings = library.load_settings().unwrap_or_else(|e| {
            tubekeep_core::problems::report("runner", format!("{e}; running with the default settings"), vec![]);
            tubekeep_core::Settings::default()
        });
        let config = config.clone().with_schedule(&settings.schedule).with_settings(settings.downloads.clone());
        let config = &config;
        let mut finished: Option<(usize, usize)> = None;
        let comments_later = kind == TaskKind::Download
            && settings.downloads.comments.max > 0
            && settings.downloads.comments.when == tubekeep_core::CommentTiming::AfterFiling;
        let mut filed: Vec<YtVideoId> = Vec::new();
        let mut emit = |e: Event| {
            if let Event::RunFinished { done, failed, .. } = &e {
                finished = Some((*done, *failed));
            }
            if let Event::ItemDone { id, .. } = &e
                && comments_later
            {
                filed.push(id.clone());
            }
            self.publish(e);
        };
        let mut queued = 0;
        let result = match task {
            Task::Download => tubekeep_jobs::run(store, library, sources, config, &stop, &mut emit),
            Task::Scan(ids) => tubekeep_jobs::scan(store, library, sources, &settings.subscriptions, config.pause, &stop, ids, &mut emit)
                .map(|(end, n)| {
                    queued = n;
                    end
                }),
            Task::Refresh(ids) => {
                let scheduled = ids.is_empty();
                let ids = if ids.is_empty() {
                    store.refresh_candidates().map(|c| tubekeep_jobs::due(&c, unix_now(), &config.refresh))
                } else {
                    Ok(ids.iter().map(|id| (id.clone(), tubekeep_jobs::Reason::Asked)).collect())
                };
                ids.map_err(tubekeep_jobs::JobError::from)
                    .and_then(|ids| tubekeep_jobs::refresh(store, library, sources, config, &stop, &ids, &mut emit))
                    // The channels and playlists due come after the videos, while YouTube is still answering.
                    .and_then(|end| {
                        if !scheduled || end != tubekeep_jobs::RunEnd::Drained {
                            return Ok(end);
                        }
                        let (end, r) = tubekeep_jobs::refresh_collections(store, library, sources, config, &stop)?;
                        eprintln!("[refresh] {} channels and {} playlists looked at again", r.channels, r.playlists);
                        for n in r.notes {
                            eprintln!("[refresh] {n}");
                        }
                        Ok(end)
                    })
            }
        };
        if kind == TaskKind::Download && finished.is_some_and(|(done, _)| done > 0) {
            crate::jellyfin::scan_after_downloads(library);
        }
        // New or refreshed videos may have new subtitles: the transcript index catches up on its own thread.
        if kind != TaskKind::Scan && finished.is_some_and(|(done, _)| done > 0) {
            self.upkeep.poke();
            crate::files_job::poke(); // new videos, new SponsorBlock segments
        }
        crate::notify::after_task(
            &settings.notifications,
            kind,
            result.as_ref().ok(),
            finished,
            result.as_ref().err().map(ToString::to_string),
        );
        RUNNER_BUSY.store(false, Ordering::SeqCst);
        let mut st = lock(&self.status);
        st.running = None;
        st.current = None;
        st.pause_until = None;
        let run_end = result.as_ref().ok().cloned();
        match result {
            Ok(end) => {
                eprintln!("[runner] {kind:?} ended: {end:?}");
                match &end {
                    RunEnd::NeedsFix { message } => {
                        tubekeep_core::problems::report("runner", format!("{kind:?} stopped: {message}"), vec![])
                    }
                    RunEnd::BackOff { message, .. } => {
                        tubekeep_core::problems::report("runner", format!("{kind:?} paused, YouTube is throttling: {message}"), vec![])
                    }
                    RunEnd::Drained | RunEnd::Stopped => {}
                }
                if let RunEnd::BackOff { until, .. } = end {
                    st.blocked_until = Some(until);
                    // Kept across a restart (an image update, a reboot): a fresh start must not ask YouTube at once.
                    if let Err(e) = store.meta_set(HOLDOFF_KEY, &until.to_string()) {
                        tubekeep_core::problems::report("runner", format!("the hold-off was not saved: {e}"), vec![]);
                    }
                }
                if kind == TaskKind::Refresh
                    && let Some(r) = &st.refresh
                    && let Err(e) = store.meta_set(REFRESH_REPORT_KEY, &serde_json::to_string(r).unwrap_or_default())
                {
                    eprintln!("[runner] the refresh report was not saved: {e}");
                }
                st.last_end = Some(end);
                st.last_end_at = Some(unix_now());
                st.last_end_task = Some(kind);
            }
            Err(e) => {
                tubekeep_core::problems::report("runner", format!("{kind:?} failed: {e}"), vec![]);
                st.problem = Some(e.to_string());
            }
        }
        if let Err(e) = store.write_state_file(&library.state_file(), &now_rfc3339()) {
            tubekeep_core::problems::report("runner", format!("state export failed: {e}"), vec![]);
            st.problem = Some(format!("state export: {e}"));
        }
        (queued, filed, run_end)
    }

    /// Updates the snapshot, then fans the event out (nobody listening is fine).
    fn publish(&self, e: Event) {
        {
            let mut st = lock(&self.status);
            match &e {
                Event::RunStarted { pending } => {
                    st.run = Some(RunCount { total: *pending, ..RunCount::default() });
                }
                Event::ItemStarted { id, title } => {
                    st.current = Some(Current::new(id.clone(), title.clone()));
                    st.pause_until = None;
                }
                Event::Described { id, title, channel } => {
                    if let Some(c) = st.current.as_mut().filter(|c| c.id == *id) {
                        (c.title, c.channel) = (title.clone(), channel.clone());
                    }
                }
                Event::Stage { stage, detail, .. } => {
                    if let Some(c) = &mut st.current {
                        (c.stage, c.detail) = (Some(*stage), detail.clone());
                        (c.fraction, c.speed, c.eta_seconds) = (None, None, None);
                        if c.steps.len() < STEPS {
                            c.steps.push(Step { stage: *stage, detail: detail.clone(), at: now_f64() });
                        }
                    }
                }
                Event::Progress { fraction, downloaded_bytes, total_bytes, speed, eta_seconds, part, stream, .. } => {
                    if let Some(c) = &mut st.current {
                        (c.fraction, c.downloaded_bytes, c.total_bytes) = (*fraction, *downloaded_bytes, *total_bytes);
                        (c.speed, c.eta_seconds, c.part, c.stream) = (*speed, *eta_seconds, Some(*part), stream.clone());
                    }
                }
                Event::Note { text, .. } => {
                    if let Some(c) = &mut st.current {
                        c.notes.push(text.clone());
                    }
                }
                Event::Wait { id, seconds, why } => {
                    if let Some(c) = st.current.as_mut().filter(|c| c.id == *id) {
                        (c.wait_until, c.wait_why) = (Some(now_f64() + seconds), Some(why.clone()));
                    }
                }
                Event::Pause { seconds } => {
                    st.pause_until =
                        Some(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) + seconds);
                }
                // The scheduled refresh's numbers; a refresh of videos asked for by hand does not replace them.
                Event::RefreshReport { report } if report.due.asked == 0 => st.refresh = Some(report.clone()),
                Event::ItemDone { id, path } => st.finish(id, Outcome::Done, path.clone(), None),
                Event::ItemFailed { id, error } => st.finish(id, Outcome::Failed, error.clone(), None),
                Event::ItemWaiting { id, until, error } => st.finish(id, Outcome::Waiting, error.clone(), Some(*until)),
                _ => {}
            }
        }
        let _ = self.events.send(e);
    }
}

/// Merges waiting requests, keeping the order of first appearance: at most one download run; all explicit
/// refresh ids in one refresh, then one "what is due" refresh if any was asked ("due" may not contain the
/// explicit ids, so neither absorbs the other).
fn coalesce(tasks: Vec<Task>) -> Vec<Task> {
    let mut out: Vec<Task> = Vec::new();
    let mut due = false;
    let mut ids: BTreeSet<YtVideoId> = BTreeSet::new();
    let mut download = false;
    let mut scan_all = false;
    let mut scan_ids: Vec<String> = Vec::new();
    let mut order: Vec<TaskKind> = Vec::new();
    for t in tasks {
        match t {
            Task::Scan(v) => {
                if v.is_empty() {
                    scan_all = true;
                }
                for id in v {
                    if !scan_ids.contains(&id) {
                        scan_ids.push(id);
                    }
                }
                if !order.contains(&TaskKind::Scan) {
                    order.push(TaskKind::Scan);
                }
            }
            Task::Download => {
                download = true;
                if !order.contains(&TaskKind::Download) {
                    order.push(TaskKind::Download);
                }
            }
            Task::Refresh(v) => {
                if v.is_empty() {
                    due = true;
                }
                ids.extend(v);
                if !order.contains(&TaskKind::Refresh) {
                    order.push(TaskKind::Refresh);
                }
            }
        }
    }
    for k in order {
        match k {
            TaskKind::Download if download => out.push(Task::Download),
            TaskKind::Refresh => {
                if !ids.is_empty() {
                    out.push(Task::Refresh(ids.iter().cloned().collect()));
                }
                if due {
                    out.push(Task::Refresh(Vec::new()));
                }
            }
            TaskKind::Download | TaskKind::Comments => {}
            // "Everything" covers the named ones (all active ones; a paused one named alone is scanned alone).
            TaskKind::Scan if scan_all => out.push(Task::Scan(Vec::new())),
            TaskKind::Scan => out.push(Task::Scan(scan_ids.clone())),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Config, RunEnd, Sources, Task, Worker, coalesce};
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;
    use tubekeep_core::YtVideoId;
    use tubekeep_files::Library;
    use tubekeep_net::{NetError, Segment, Votes};
    use tubekeep_ytdlp::{CommentPass, DownloadPlan, Listing, Probe, Progress, YtError};

    #[test]
    fn requests_coalesce() {
        let a: tubekeep_core::YtVideoId = "jNQXAC9IVRw".parse().expect("id");
        let b: tubekeep_core::YtVideoId = "dQw4w9WgXcQ".parse().expect("id");
        let got = coalesce(vec![
            Task::Download,
            Task::Refresh(vec![a.clone()]),
            Task::Download,
            Task::Refresh(vec![b.clone(), a.clone()]),
            Task::Refresh(vec![]),
        ]);
        assert_eq!(got, vec![Task::Download, Task::Refresh(vec![b, a]), Task::Refresh(vec![])]);
        assert_eq!(coalesce(vec![Task::Download, Task::Download]), vec![Task::Download]);
    }

    /// YouTube asking for a pause at every video. The first probe says it began and waits until the test lets it
    /// answer, so tasks can be queued behind it; listings are counted.
    struct Throttled {
        began: Mutex<mpsc::Sender<()>>,
        answer: Mutex<mpsc::Receiver<()>>,
        probes: AtomicUsize,
        lists: AtomicUsize,
    }

    impl Sources for Throttled {
        fn probe(&self, _: &YtVideoId, _: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
            if self.probes.fetch_add(1, Ordering::SeqCst) == 0 {
                let _ = self.began.lock().expect("began").send(());
                let _ = self.answer.lock().expect("answer").recv_timeout(Duration::from_secs(20));
            }
            Err(YtError::RateLimited)
        }
        fn list(&self, _: &str, _: Option<u32>) -> Result<Listing, YtError> {
            self.lists.fetch_add(1, Ordering::SeqCst);
            Ok(Listing::default())
        }
        fn download(&self, _: &DownloadPlan, _: &Path, _: &dyn Fn() -> bool, _: &mut dyn FnMut(Progress)) -> Result<(), YtError> {
            Err(YtError::RateLimited)
        }
        fn sponsorblock(&self, _: &YtVideoId) -> Result<Vec<Segment>, NetError> {
            Ok(Vec::new())
        }
        fn votes(&self, _: &YtVideoId) -> Result<Option<Votes>, NetError> {
            Ok(None)
        }
        fn subtitles(&self, _: &DownloadPlan, _: &Path) -> Result<(), YtError> {
            Ok(())
        }
        fn metadata(&self, _: &YtVideoId, _: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
            Err(YtError::RateLimited)
        }
        fn thumbnail(&self, _: &str) -> Result<Option<Vec<u8>>, NetError> {
            Ok(None)
        }
    }

    struct Running {
        _dir: tempfile::TempDir,
        worker: Worker,
        youtube: Arc<Throttled>,
        answer: mpsc::Sender<()>,
    }

    /// A worker in the middle of a download, with a scan waiting behind it.
    fn downloading_with_a_scan_waiting() -> Running {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().join("library");
        let library = Library::new(&root);
        std::fs::create_dir_all(root.join(".tubekeep")).expect("mkdir");
        let db = library.index_db();
        let store = tubekeep_store::Store::open(&db).expect("store");
        let id: YtVideoId = "jNQXAC9IVRw".parse().expect("id");
        let at = || "2026-12-22T00:00:00Z".to_owned();
        store.queue_put(&tubekeep_store::QueueItem::pending(id, tubekeep_core::Keep::Archive, false, at(), None), false).expect("queue");
        store
            .sub_put(&tubekeep_store::Subscription {
                id: "UC4QobU6STFB0P71PMvOGN5A".into(),
                kind: tubekeep_store::SubKind::Channel,
                name: "jawed".into(),
                keep: tubekeep_core::Keep::Archive,
                limits: tubekeep_core::Limits::default(),
                active: true,
                added_at: at(),
                added_by: None,
                scanned_at: None,
                last_added: 0,
                last_error: None,
            })
            .expect("sub");
        // No pause between a scan's listings: the runner takes the pace from the settings.
        let mut settings = tubekeep_core::Settings::default();
        settings.downloads.pause_seconds = 0;
        library.save_settings(&settings).expect("settings");
        let ((began, begun), (answer, wait)) = (mpsc::channel(), mpsc::channel());
        let youtube = Arc::new(Throttled {
            began: Mutex::new(began),
            answer: Mutex::new(wait),
            probes: AtomicUsize::new(0),
            lists: AtomicUsize::new(0),
        });
        let upkeep = Arc::new(crate::upkeep::Upkeep::start(root.clone(), db.clone()));
        let config = Config::new(library.work_dir());
        let worker = Worker::start(library, db, Arc::clone(&youtube) as Arc<dyn Sources + Send + Sync>, config, upkeep).expect("worker");
        worker.submit(Task::Download).expect("download");
        begun.recv_timeout(Duration::from_secs(20)).expect("the download began");
        worker.submit(Task::Scan(vec![])).expect("scan");
        Running { _dir: dir, worker, youtube, answer }
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while !f() {
            assert!(std::time::Instant::now() < end, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_task_already_waiting_sits_out_the_hold_off() {
        let r = downloading_with_a_scan_waiting();
        r.answer.send(()).expect("answer");
        until("the download ends in a hold-off", || matches!(r.worker.status().last_end, Some(RunEnd::BackOff { .. })));
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(r.youtube.lists.load(Ordering::SeqCst), 0, "the waiting scan asked YouTube during the hold-off");
        assert!(r.worker.lift_holdoff());
        until("the scan runs once the hold-off is lifted", || r.youtube.lists.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn nothing_starts_after_a_shutdown() {
        let r = downloading_with_a_scan_waiting();
        r.worker.shutdown();
        r.answer.send(()).expect("answer");
        until("the download ends", || r.worker.status().running.is_none());
        // Without a hold-off in the way, only the shutdown keeps the scan from starting.
        r.worker.lift_holdoff();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(r.youtube.lists.load(Ordering::SeqCst), 0, "a task started while the server was ending");
    }
}

//! The upkeep pass: its own thread runs a list of named steps ([`STEPS`]) one after another, at start and after
//! every run that brought or refreshed videos (and after a settings change). Each step only does what is left
//! (the first pass reads everything, later ones only what changed). Pokes that arrive while a pass runs become one
//! more pass, never two at once. Files and the index only: no step asks YouTube.

use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, PoisonError};
use tubekeep_files::Library;
use tubekeep_store::Store;

use crate::background::{self, State};

/// What a step did, for its card on the Background page and the log.
struct Done {
    /// Its card's line ("Up to date…").
    detail: String,
    /// What failed (the first one is shown, all are counted).
    failed: Vec<String>,
    /// A log line, when there is news.
    log: Option<String>,
}

/// Reports progress: `(done, total)`.
type Progress<'a> = &'a dyn Fn(usize, usize);

/// One step of the pass.
struct Step {
    id: &'static str,
    name: &'static str,
    /// Its card's line while it runs.
    doing: &'static str,
    /// `Ok(None)`: nothing to do this time (the card keeps its last line).
    run: fn(&Library, &Store, Progress) -> Result<Option<Done>, String>,
}

/// The pass, in order: what the pages need most comes first.
const STEPS: &[Step] = &[
    Step { id: "transcripts", name: "Transcript index", doing: "Reading new and changed subtitle files…", run: transcripts },
    Step { id: "thumbs", name: "Small pictures", doing: "Making the grids' small pictures that are missing…", run: thumbs },
    Step {
        id: "file-details",
        name: "File details",
        doing: "Reading what each media file holds (codecs, resolution, size) into the index…",
        run: file_details,
    },
    Step {
        id: "missing",
        name: "Missing subtitles and comments",
        doing: "Working out what each video lacks of the subtitles and comments the settings want…",
        run: missing_gaps,
    },
];

pub struct Upkeep {
    tx: Mutex<Sender<()>>,
}

impl Upkeep {
    /// Starts the thread; it waits for [`Upkeep::poke`].
    pub fn start(root: PathBuf, db: PathBuf) -> Upkeep {
        let (tx, rx) = channel::<()>();
        let spawned = std::thread::Builder::new().name("tubekeep-upkeep".into()).spawn(move || {
            let library = Library::new(&root);
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                match Store::open(&db) {
                    Ok(store) => STEPS.iter().for_each(|s| step(s, &library, &store)),
                    Err(e) => tubekeep_core::problems::report("upkeep", format!("{}: {e}", db.display()), vec![]),
                }
            }
        });
        if let Err(e) = spawned {
            tubekeep_core::problems::report("upkeep", format!("thread: {e}"), vec![]);
        }
        Upkeep { tx: Mutex::new(tx) }
    }

    /// Asks for a pass (soon, once).
    pub fn poke(&self) {
        let _ = self.tx.lock().unwrap_or_else(PoisonError::into_inner).send(());
    }
}

/// Runs one step and keeps its card and the log current.
fn step(s: &Step, library: &Library, store: &Store) {
    background::update(s.id, s.name, |j| {
        j.state = State::Running;
        j.detail = s.doing.into();
        (j.done, j.total) = (None, None);
    });
    let progress = |done: usize, total: usize| {
        if done.is_multiple_of(25) || done == total {
            background::update(s.id, s.name, |j| (j.done, j.total) = (Some(done as u64), Some(total as u64)));
        }
    };
    let result = (s.run)(library, store, &progress);
    background::update(s.id, s.name, |j| {
        j.state = State::Idle;
        match &result {
            Ok(Some(d)) => {
                j.detail = d.detail.clone();
                j.failed = d.failed.len() as u64;
                j.last_error = d.failed.first().cloned();
            }
            Ok(None) => {}
            Err(e) => j.last_error = Some(e.clone()),
        }
    });
    match result {
        Ok(Some(Done { log: Some(line), failed, .. })) => {
            eprintln!("[{}] {line}", s.id);
            for e in failed.iter().take(20) {
                eprintln!("[{}]   {e}", s.id);
            }
        }
        Ok(_) => {}
        Err(e) => {
            eprintln!("[{}] {e}", s.id);
            tubekeep_core::problems::report(s.id, format!("{}: {e}", s.name), vec![]);
        }
    }
}

/// Every subtitle track's text in the search index (the first pass reads them all, later ones what changed).
fn transcripts(library: &Library, store: &Store, _: Progress) -> Result<Option<Done>, String> {
    let r = tubekeep_jobs::index_transcripts(library, store, &|| false).map_err(|e| e.to_string())?;
    let failed: Vec<String> = r.failed.iter().map(ToString::to_string).collect();
    if !failed.is_empty() {
        let mut detail: Vec<String> = failed.iter().take(20).cloned().collect();
        if failed.len() > 20 {
            detail.push(format!("… and {} more", failed.len() - 20));
        }
        tubekeep_core::problems::report("transcripts", format!("{} subtitle tracks could not be read", failed.len()), detail);
    }
    let news = r.indexed > 0 || r.dropped > 0;
    Ok(Some(Done {
        detail: format!("Up to date: {} tracks read this time, {} unchanged.", r.indexed, r.unchanged),
        log: news.then(|| format!("{} tracks read ({} lines), {} dropped, {} up to date", r.indexed, r.lines, r.dropped, r.unchanged)),
        failed,
    }))
}

/// The grids' small pictures that are missing (see [`crate::media::warm`]), so a first visit does not wait.
fn thumbs(library: &Library, store: &Store, _: Progress) -> Result<Option<Done>, String> {
    let n = crate::media::warm(library, store, &|| false)?;
    Ok(Some(Done {
        detail: format!("Up to date ({n} made this time)."),
        failed: Vec::new(),
        log: (n > 0).then(|| format!("{n} small pictures made ahead of time")),
    }))
}

/// The details (codecs, size…) of media files the index has none of yet, so the File panel and the statistics
/// need no ffprobe: all of them the first time, then only new or rewritten files.
fn file_details(library: &Library, store: &Store, progress: Progress) -> Result<Option<Done>, String> {
    let (n, failed) = tubekeep_jobs::backfill_media_info(store, &library.root, &|| false, progress)?;
    let news = n > 0 || !failed.is_empty();
    Ok(Some(Done {
        detail: format!("Up to date ({n} files read this time)."),
        log: news.then(|| format!("details of {n} media files read into the index, {} failed", failed.len())),
        failed,
    }))
}

/// The meta key holding [`tubekeep_jobs::missing_fingerprint`] of the settings the stored gaps were worked out with.
const MISSING_KEY: &str = "missing.settings";

/// Works out every video's gap (subtitles, comments) once, and again whenever the settings it depends on change;
/// downloads and refreshes keep it current in between.
fn missing_gaps(library: &Library, store: &Store, progress: Progress) -> Result<Option<Done>, String> {
    let settings = library.load_settings().map_err(|e| e.to_string())?;
    let print = tubekeep_jobs::missing_fingerprint(&settings.downloads);
    if store.meta_get(MISSING_KEY).ok().flatten().as_deref() == Some(print.as_str()) {
        return Ok(None);
    }
    let (read, gaps) = tubekeep_jobs::reconcile_missing(store, library, &settings.downloads, progress).map_err(|e| e.to_string())?;
    let saved = store.meta_set(MISSING_KEY, &print).is_ok();
    Ok(Some(Done {
        detail: format!("{gaps} of {read} videos lack something; the nightly refresh brings it (older videos slowly)."),
        failed: Vec::new(),
        log: Some(format!(
            "{gaps} of {read} videos lack subtitles or comments the settings want{}",
            if saved { "" } else { " (not remembered)" }
        )),
    }))
}

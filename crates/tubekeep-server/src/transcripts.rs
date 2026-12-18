//! The transcript index's own thread: one pass at start (the first one reads every subtitle file, later
//! ones only what changed) and one after every run that brought or refreshed videos. Pokes that arrive while
//! a pass runs become one more pass, never two at once.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use tubekeep_files::Library;
use tubekeep_store::Store;

pub struct Indexer {
    tx: Mutex<Sender<()>>,
    running: Arc<AtomicBool>,
}

impl Indexer {
    /// Starts the thread; it waits for [`Indexer::poke`].
    pub fn start(root: PathBuf, db: PathBuf) -> Indexer {
        let (tx, rx) = channel::<()>();
        let running = Arc::new(AtomicBool::new(false));
        let busy = Arc::clone(&running);
        let spawned = std::thread::Builder::new().name("tubekeep-transcripts".into()).spawn(move || {
            let library = Library::new(&root);
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                busy.store(true, Ordering::SeqCst);
                let result = Store::open(&db)
                    .map_err(|e| format!("{}: {e}", db.display()))
                    .and_then(|store| tubekeep_jobs::index_transcripts(&library, &store, &|| false));
                busy.store(false, Ordering::SeqCst);
                match result {
                    Ok(r) => {
                        if r.indexed > 0 || r.dropped > 0 {
                            eprintln!(
                                "[transcripts] {} tracks read ({} lines), {} dropped, {} up to date",
                                r.indexed, r.lines, r.dropped, r.unchanged
                            );
                        }
                        for f in r.failed.iter().take(5) {
                            eprintln!("[transcripts] not read: {f}");
                        }
                        if r.failed.len() > 5 {
                            eprintln!("[transcripts] … and {} more not read", r.failed.len() - 5);
                        }
                    }
                    Err(e) => eprintln!("[transcripts] {e}"),
                }
            }
        });
        if let Err(e) = spawned {
            eprintln!("[transcripts] thread: {e}");
        }
        Indexer { tx: Mutex::new(tx), running }
    }

    /// Asks for a pass (soon, once).
    pub fn poke(&self) {
        let _ = self.tx.lock().unwrap_or_else(PoisonError::into_inner).send(());
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

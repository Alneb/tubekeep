//! The runner's controls: the stop button, the single-instance lock, and the pause between videos.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// A cooperative stop request, shared between the runner and whoever holds the button (the CLI, the
/// server's task tray). Cheap to clone. Checked between videos, between stages, inside a download (yt-dlp
/// is killed, its partial files kept) and during the pause between videos (which it cuts short).
#[derive(Clone, Default)]
pub struct Stop(Arc<(Mutex<bool>, Condvar)>);

impl Stop {
    pub fn new() -> Stop {
        Stop::default()
    }

    pub fn request(&self) {
        let (flag, cv) = &*self.0;
        *flag.lock().unwrap_or_else(PoisonError::into_inner) = true;
        cv.notify_all();
    }

    pub fn requested(&self) -> bool {
        *self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sleeps for `d`, or less if a stop is requested meanwhile. Returns whether it was.
    pub fn sleep(&self, d: Duration) -> bool {
        let (flag, cv) = &*self.0;
        let guard = flag.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = cv.wait_timeout_while(guard, d, |stopped| !*stopped).unwrap_or_else(PoisonError::into_inner);
        *guard
    }
}

/// Proof that this process is the only runner for a library: an OS file lock on `<library>/.tubekeep/run.lock`,
/// released when this value is dropped — also when the process dies, so a crash never leaves a stale lock
/// (TA's Redis lock could). The file holds the owner's pid, for the error message only.
pub struct RunLock {
    _file: File,
}

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("another tubekeep is already downloading into this library (lock {path}, held by pid {holder})")]
    Busy { path: PathBuf, holder: String },
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
}

impl RunLock {
    pub fn acquire(path: &Path) -> Result<RunLock, LockError> {
        let io = |source| LockError::Io { path: path.to_owned(), source };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        // Not truncated before the lock is held: the current holder's pid must stay readable.
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(io)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                let holder = std::fs::read_to_string(path).unwrap_or_default().trim().to_owned();
                return Err(LockError::Busy { path: path.to_owned(), holder: if holder.is_empty() { "?".into() } else { holder } });
            }
            Err(TryLockError::Error(e)) => return Err(io(e)),
        }
        file.set_len(0).map_err(io)?;
        write!(file, "{}", std::process::id()).map_err(io)?;
        Ok(RunLock { _file: file })
    }

    /// [`acquire`](Self::acquire), but a busy lock is tried again until `patience` runs out. For a runner in the
    /// same process as the lock's last holder: a child spawned meanwhile by any thread holds a copy of the lock's
    /// descriptor between its fork and exec, so a just-released lock can read as busy for a moment.
    pub fn acquire_patiently(path: &Path, patience: Duration) -> Result<RunLock, LockError> {
        let until = std::time::Instant::now() + patience;
        loop {
            match Self::acquire(path) {
                Err(LockError::Busy { .. }) if std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
                other => return other,
            }
        }
    }
}

/// The pause between two videos: `base` × a random factor in [0.5, 1.5), so requests do not arrive on a
/// fixed beat (TA's `sleep_interval` rule). A small xorshift is plenty for this; no crypto needed.
pub struct Jitter {
    state: u64,
}

impl Jitter {
    pub fn seeded(seed: u64) -> Jitter {
        Jitter { state: seed | 1 }
    }

    pub fn from_clock() -> Jitter {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(1);
        Jitter::seeded(nanos as u64 ^ u64::from(std::process::id()) << 32)
    }

    pub fn pause(&mut self, base: Duration) -> Duration {
        // xorshift64*
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        let r = self.state.wrapping_mul(0x2545_F491_4F6C_DD1D);
        let unit = (r >> 11) as f64 / (1u64 << 53) as f64; // [0, 1)
        base.mul_f64(0.5 + unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_cuts_a_sleep_short() {
        let stop = Stop::new();
        let other = stop.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            other.request();
        });
        let started = std::time::Instant::now();
        assert!(stop.sleep(Duration::from_secs(30)), "woken by the stop");
        assert!(started.elapsed() < Duration::from_secs(5));
        t.join().expect("join");
        assert!(stop.requested());
        assert!(!Stop::new().sleep(Duration::from_millis(1)), "a plain timeout is not a stop");
    }

    #[test]
    fn only_one_lock_holder() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join(".tubekeep/run.lock");
        let first = RunLock::acquire(&path).expect("first");
        match RunLock::acquire(&path) {
            Err(LockError::Busy { holder, .. }) => assert_eq!(holder, std::process::id().to_string()),
            other => panic!("expected Busy, got {:?}", other.err()),
        }
        drop(first);
        assert!(RunLock::acquire(&path).is_ok(), "released on drop");
        let held = RunLock::acquire(&path).expect("held");
        let t = std::time::Instant::now();
        assert!(matches!(RunLock::acquire_patiently(&path, Duration::from_millis(300)), Err(LockError::Busy { .. })));
        assert!(t.elapsed() >= Duration::from_millis(300), "it waited before giving up");
        drop(held);
        assert!(RunLock::acquire_patiently(&path, Duration::from_millis(300)).is_ok());
    }

    #[test]
    fn jitter_stays_within_half_to_one_and_a_half() {
        let mut j = Jitter::seeded(42);
        let base = Duration::from_secs(10);
        let pauses: Vec<Duration> = (0..1000).map(|_| j.pause(base)).collect();
        assert!(pauses.iter().all(|p| *p >= Duration::from_secs(5) && *p < Duration::from_secs(15)));
        let mean = pauses.iter().map(Duration::as_secs_f64).sum::<f64>() / 1000.0;
        assert!((9.0..11.0).contains(&mean), "mean {mean}");
    }
}

//! What runs in the background besides the runner (the transcript index, the small pictures, the file updates):
//! each job says here what it is doing, and `GET /api/v1/background` shows it in the web UI.

use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

/// What a job is doing, as the web UI names it.
#[derive(Debug, Clone, Copy, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    /// For its next turn (or for the runner to finish).
    Waiting,
    /// Between two pieces of work, until `until`.
    Resting,
    /// After failures, until `until`.
    Paused,
    /// Nothing to do.
    #[default]
    Idle,
    Off,
}

/// One background job, as the web UI shows it.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Job {
    pub id: &'static str,
    pub name: &'static str,
    pub state: State,
    /// In words: what it does now, or did last.
    pub detail: String,
    pub done: Option<u64>,
    pub total: Option<u64>,
    /// When a pause or rest ends (RFC 3339).
    pub until: Option<String>,
    pub last_error: Option<String>,
    /// How many items are waiting for a retry after failing.
    pub failed: u64,
    pub updated_at: String,
    /// When its current run began (RFC 3339; rests and waits included): with `done` and `total`, the page
    /// estimates when it will be done.
    pub started_at: Option<String>,
}

static JOBS: Mutex<BTreeMap<&'static str, Job>> = Mutex::new(BTreeMap::new());

/// Changes job `id` (made on first use, named `name`).
pub fn update(id: &'static str, name: &'static str, f: impl FnOnce(&mut Job)) {
    let mut jobs = JOBS.lock().unwrap_or_else(PoisonError::into_inner);
    let job = jobs.entry(id).or_insert_with(|| Job { id, name, ..Job::default() });
    // A run begins when the job leaves idle (or off); its rests and waits belong to the same run.
    let was_idle = matches!(job.state, State::Idle | State::Off);
    f(job);
    let now = jiff::Timestamp::now().to_string();
    if job.state == State::Running && was_idle {
        job.started_at = Some(now.clone());
    }
    job.updated_at = now;
}

/// Every job, in a fixed order.
pub fn list() -> Vec<Job> {
    JOBS.lock().unwrap_or_else(PoisonError::into_inner).values().cloned().collect()
}

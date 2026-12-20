//! The state export: everything in the index that is NOT YouTube's and NOT in a sidecar — per-user watching,
//! the download queue and the subscriptions — written to one JSON file next to the library (`<library>/.tubekeep/state/state.json`).
//! The index can always be rebuilt from the files; with this file, losing the database loses nothing else.
//! Import merges: newer user rows win, queue rows already present are left alone.

use crate::{QueueItem, Store, StoreError, Waiting};
use serde_json::{Value, json};
use std::path::Path;
use tubekeep_core::watch::QueueState;

/// Bumped when the shape changes; an import refuses versions it does not know.
const STATE_VERSION: u64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum StateFileError {
    #[error("{path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("{path}: not a tubekeep state file: {message}")]
    Format { path: String, message: String },
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// What an import changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imported {
    pub user_rows: usize,
    pub queue_rows: usize,
    pub sub_rows: usize,
}

impl Store {
    /// Writes the export atomically (temp file + rename), so a crash never leaves half a file.
    pub fn write_state_file(&self, path: &Path, exported_at: &str) -> Result<(), StateFileError> {
        let io = |source| StateFileError::Io { path: path.display().to_string(), source };
        let queue: Vec<Value> = self.queue_list()?.iter().map(queue_json).collect();
        let doc = json!({
            "tubekeep_state": STATE_VERSION,
            "exported_at": exported_at,
            "user_video": self.export_user_state()?,
            "queue": queue,
            // Added later within version 1: an older file simply has none.
            "subscriptions": self.sub_list()?,
            "later": self.export_later()?,
            "playlists": self.export_user_playlists()?,
        });
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&doc).unwrap_or_default()).map_err(io)?;
        std::fs::rename(&tmp, path).map_err(io)?;
        Ok(())
    }

    /// Merges an export back in. A missing file is not an error (`Ok(None)`): a fresh library has none.
    pub fn read_state_file(&self, path: &Path) -> Result<Option<Imported>, StateFileError> {
        let name = path.display().to_string();
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(StateFileError::Io { path: name, source }),
        };
        let bad = |message: String| StateFileError::Format { path: name.clone(), message };
        let doc: Value = serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
        match doc.get("tubekeep_state").and_then(Value::as_u64) {
            Some(STATE_VERSION) => {}
            other => return Err(bad(format!("version {other:?}, this tubekeep reads {STATE_VERSION}"))),
        }
        let list = |k: &str| doc.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        let user_rows = self.import_user_state(&list("user_video"))?
            + self.import_later(&list("later"))?
            + self.import_user_playlists(&list("playlists"))?;
        let mut queue_rows = 0;
        for row in list("queue") {
            let item = queue_from_json(&row).ok_or_else(|| bad(format!("unreadable queue row {row}")))?;
            if self.queue_get(&item.id)?.is_none() && self.queue_put(&item, true)? {
                queue_rows += 1;
            }
        }
        let mut sub_rows = 0;
        for row in list("subscriptions") {
            let sub: crate::Subscription =
                serde_json::from_value(row.clone()).map_err(|e| bad(format!("unreadable subscription {row}: {e}")))?;
            if self.sub_get(&sub.id)?.is_none() {
                self.sub_put(&sub)?;
                sub_rows += 1;
            }
        }
        Ok(Some(Imported { user_rows, queue_rows, sub_rows }))
    }
}

fn queue_json(i: &QueueItem) -> Value {
    let message = match (&i.state, &i.waiting) {
        (QueueState::Failed { message }, _) => Some(message.clone()),
        (_, Some(w)) => Some(w.last_error.clone()),
        _ => None,
    };
    json!({
        "video": i.id.as_str(), "title": i.title, "channel_name": i.channel_name, "state": i.state.code(),
        "message": message, "keep": i.keep.to_code(), "added_at": i.added_at, "added_by": i.added_by,
        "attempts": i.attempts, "retry_at": i.waiting.as_ref().map(|w| w.until), "audio_only": i.audio_only,
        "replace_height": i.replace_height,
    })
}

fn queue_from_json(v: &Value) -> Option<QueueItem> {
    let s = |k: &str| v.get(k).and_then(Value::as_str);
    let message = s("message").map(str::to_owned);
    let state = QueueState::from_code(s("state")?, message.clone())?;
    let waiting = match (&state, v.get("retry_at").and_then(Value::as_i64)) {
        (QueueState::Pending { .. }, Some(until)) => Some(Waiting { until, last_error: message.unwrap_or_default() }),
        _ => None,
    };
    Some(QueueItem {
        id: s("video")?.parse().ok()?,
        title: s("title").unwrap_or("").to_owned(),
        channel_name: s("channel_name").unwrap_or("").to_owned(),
        state,
        keep: s("keep")?.parse().ok()?,
        added_at: s("added_at")?.to_owned(),
        added_by: s("added_by").map(str::to_owned),
        attempts: v.get("attempts").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
        waiting,
        audio_only: v.get("audio_only").and_then(Value::as_bool).unwrap_or(false),
        replace_height: v.get("replace_height").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()),
    })
}

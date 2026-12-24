//! Deleting a video, TubeArchivist's two buttons: "delete" and "delete and ignore". Irreversible: the files are
//! removed (no trash folder, as in TA), then the index forgets the video. Ignoring leaves an `ignored` queue
//! item, so adding the video again (by hand, and later by a subscription) is refused until someone retries it.

use crate::auth::Admin;
use crate::{ApiError, App};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tubekeep_core::watch::QueueState;
use tubekeep_files::now_rfc3339;
use tubekeep_store::QueueItem;

#[derive(Deserialize)]
pub struct How {
    #[serde(default)]
    ignore: bool,
}

#[derive(Serialize)]
pub struct Deleted {
    /// The file names removed from the channel folder.
    removed_files: Vec<String>,
    ignored: bool,
    /// Set when the state export could not be rewritten (the deletion itself happened).
    warning: Option<String>,
}

pub async fn video_delete(
    State(app): State<Arc<App>>,
    Admin(me): Admin,
    Path(id): Path<String>,
    Query(how): Query<How>,
) -> Result<Json<Deleted>, ApiError> {
    let id = crate::api::parse_video(&id)?;
    if app.worker.status().current.is_some_and(|c| *c.id == id) {
        return Err(ApiError::conflict("the runner is working on this video right now; stop it or wait, then delete"));
    }
    let i = id.clone();
    let detail = app.db(move |s| s.video(&i)).await?.ok_or_else(|| ApiError::not_found("not in the library"))?;

    let lib = Arc::clone(&app);
    let (dir, stem) = (detail.channel_dir.clone(), detail.stem.clone());
    let removed_files = tokio::task::spawn_blocking(move || lib.library.delete_video(&dir, &stem))
        .await
        .map_err(|e| ApiError::internal(format!("delete task: {e}")))?
        .map_err(|e| {
            ApiError::internal(format!("deleting the files stopped (the index is unchanged; a rescan shows what is left): {e}"))
        })?;

    // Nothing could download an own video again, so there is nothing to ignore.
    let ignore = id.youtube().filter(|_| how.ignore).map(|yt| QueueItem {
        state: QueueState::Ignored,
        title: detail.row.title.clone(),
        channel_name: detail.row.channel_name.clone(),
        ..QueueItem::pending(yt, detail.row.keep, false, now_rfc3339(), Some(me.name.clone()))
    });
    let ignored = ignore.is_some();
    let (i, state_file) = (id.clone(), app.library.state_file());
    let warning = app
        .db(move |s| {
            s.video_delete(&i, ignore.as_ref())?;
            // The queue is part of the state export: an "ignore" must survive losing the database.
            Ok(s.write_state_file(&state_file, &now_rfc3339()).err().map(|e| format!("state export: {e}")))
        })
        .await?;
    eprintln!("[serve] {} deleted {id} ({} files){}", me.name, removed_files.len(), if ignored { ", ignored" } else { "" });
    Ok(Json(Deleted { removed_files, ignored, warning }))
}

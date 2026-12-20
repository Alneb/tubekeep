//! The library's settings over the API (administrators): `GET` / `PUT /api/v1/settings`. The same file the CLI's
//! `tubekeep config` edits; the runner reads it at the start of each task, so a change applies to the next run.

use crate::auth::User;
use crate::{ApiError, App};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use std::sync::Arc;
use tubekeep_core::Settings;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/settings", get(read).put(write))
}

fn admin(me: &User) -> Result<(), ApiError> {
    if me.admin {
        Ok(())
    } else {
        Err(ApiError::new(StatusCode::FORBIDDEN, "only an administrator can see or change the library's settings"))
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, ApiError> + Send + 'static) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ApiError::internal(format!("settings task: {e}")))?
}

async fn read(State(app): State<Arc<App>>, me: User) -> Result<Json<Settings>, ApiError> {
    admin(&me)?;
    let app = Arc::clone(&app);
    let s = blocking(move || app.library.load_settings().map_err(|e| ApiError::internal(e.to_string()))).await?;
    Ok(Json(s))
}

/// Replaces the settings with the body (missing fields take their defaults); answers what was saved.
async fn write(State(app): State<Arc<App>>, me: User, Json(s): Json<Settings>) -> Result<Json<Settings>, ApiError> {
    admin(&me)?;
    s.check().map_err(ApiError::bad_request)?;
    let saving = Arc::clone(&app);
    let saved = s.clone();
    blocking(move || saving.library.save_settings(&saved).map_err(|e| ApiError::internal(e.to_string()))).await?;
    crate::files_job::poke(); // the file updates follow the container, the bundling and their own switch
    app.upkeep.poke(); // its pass works out the missing subtitles again when their languages changed
    Ok(Json(s))
}

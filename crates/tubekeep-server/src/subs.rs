//! Subscriptions over the API, and the cookies file.
//!
//! - `GET  /api/v1/subscriptions`          every subscription, with the library's default sizes
//! - `POST /api/v1/subscriptions`          `{target, limits?, scan?}`: subscribe (a channel URL, `@handle`,
//!   playlist, or a video, which means its channel) and, unless `scan: false`, scan it now
//! - `PATCH /api/v1/subscriptions/{id}`    `{limits?, active?}`
//! - `DELETE /api/v1/subscriptions/{id}`   unsubscribe (the videos stay)
//! - `POST /api/v1/subscriptions/scan`     `{ids?}`: scan now (no ids: every active subscription)
//! - `GET|PUT|DELETE /api/v1/settings/cookies`  the Netscape cookies file yt-dlp uses (administrators)
//!
//! Reading is for everyone signed in; changing is for administrators (a subscription spends disk).

use crate::auth::{Admin, User};
use crate::worker::Task;
use crate::{ApiError, App};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tubekeep_core::{Keep, Limits, SubscriptionSettings, parse_target};
use tubekeep_files::now_rfc3339;
use tubekeep_store::Subscription;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/subscriptions", get(list).post(add))
        .route("/subscriptions/scan", post(scan_now))
        .route("/subscriptions/{id}", axum::routing::patch(change).delete(remove))
        .route("/settings/cookies", get(cookies).put(cookies_put).delete(cookies_delete))
        .route("/settings/cookies/check", axum::routing::post(cookies_check))
}

#[derive(Serialize)]
struct ListOut {
    subscriptions: Vec<Subscription>,
    /// The sizes a subscription without its own uses.
    defaults: SubscriptionSettings,
}

async fn list(State(app): State<Arc<App>>, _: User) -> Result<Json<ListOut>, ApiError> {
    let subscriptions = app.db(|s| s.sub_list()).await?;
    let lib = Arc::clone(&app);
    let defaults = tokio::task::spawn_blocking(move || lib.library.load_settings().map(|s| s.subscriptions).unwrap_or_default())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(ListOut { subscriptions, defaults }))
}

#[derive(Deserialize)]
struct AddIn {
    target: String,
    #[serde(default)]
    limits: Limits,
    scan: Option<bool>,
    /// Everything the channel or playlist already has, once (older videos too). A new subscription made this
    /// way is paused: it downloads, it does not follow. Without it a subscription only takes what comes out next.
    #[serde(default)]
    all: bool,
}

#[derive(Serialize)]
struct AddOut {
    subscription: Subscription,
    /// Already subscribed: nothing changed.
    existed: bool,
    /// Why the scan did not start, when one was asked for.
    scan_refused: Option<String>,
}

async fn add(State(app): State<Arc<App>>, Admin(me): Admin, Json(b): Json<AddIn>) -> Result<Json<AddOut>, ApiError> {
    let target = parse_target(&b.target).map_err(|e| ApiError::bad_request(e.to_string()))?;
    // One request to YouTube: the channel id behind a handle or a video, and the name.
    let src = Arc::clone(&app);
    let resolved = tokio::task::spawn_blocking(move || tubekeep_jobs::resolve(&*src.sources, &target))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("YouTube did not answer as expected: {e}")))?;
    let (limits, all) = (b.limits, b.all);
    let (subscription, existed) = app
        .db(move |s| {
            if let Some(old) = s.sub_get(&resolved.id)? {
                if all {
                    s.sub_set_backfill(&old.id, true)?;
                }
                return Ok((old, true));
            }
            let sub = Subscription {
                id: resolved.id,
                kind: resolved.kind,
                name: resolved.name,
                // Every download is kept; an old client's `keep` is ignored.
                keep: Keep::Archive,
                limits,
                active: !all,
                added_at: now_rfc3339(),
                added_by: Some(me.name),
                scanned_at: None,
                last_added: 0,
                last_error: None,
            };
            s.sub_put(&sub)?;
            if all {
                s.sub_set_backfill(&sub.id, true)?;
            }
            Ok((sub, false))
        })
        .await?;
    let scan_refused =
        if b.scan.unwrap_or(true) && (!existed || all) { app.worker.submit(Task::Scan(vec![subscription.id.clone()])).err() } else { None };
    Ok(Json(AddOut { subscription, existed, scan_refused }))
}

#[derive(Deserialize)]
struct ChangeIn {
    limits: Option<Limits>,
    active: Option<bool>,
}

async fn change(
    State(app): State<Arc<App>>,
    _: Admin,
    Path(id): Path<String>,
    Json(b): Json<ChangeIn>,
) -> Result<Json<Subscription>, ApiError> {
    let changed = app
        .db(move |s| {
            let Some(mut sub) = s.sub_get(&id)? else { return Ok(None) };
            if let Some(l) = b.limits {
                sub.limits = l;
            }
            if let Some(a) = b.active {
                sub.active = a;
            }
            s.sub_put(&sub)?;
            Ok(Some(sub))
        })
        .await?;
    changed.map(Json).ok_or_else(|| ApiError::not_found("no such subscription"))
}

async fn remove(State(app): State<Arc<App>>, _: Admin, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    if app.db(move |s| s.sub_remove(&id)).await? { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found("no such subscription")) }
}

#[derive(Deserialize, Default)]
struct ScanIn {
    #[serde(default)]
    ids: Vec<String>,
}

async fn scan_now(State(app): State<Arc<App>>, _: Admin, body: Option<Json<ScanIn>>) -> Result<StatusCode, ApiError> {
    let ids = body.map(|Json(b)| b.ids).unwrap_or_default();
    app.worker.submit(Task::Scan(ids)).map_err(|e| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, e))?;
    Ok(StatusCode::ACCEPTED)
}

// ---- cookies ----

#[derive(Serialize)]
struct CookiesOut {
    present: bool,
    bytes: u64,
    /// RFC 3339, when the file last changed (yt-dlp writes rotated cookies back into it).
    modified: Option<String>,
    /// Cookie lines for youtube.com in it.
    youtube_cookies: usize,
}

fn cookies_status(path: &std::path::Path) -> CookiesOut {
    let Ok(meta) = std::fs::metadata(path) else { return CookiesOut { present: false, bytes: 0, modified: None, youtube_cookies: 0 } };
    let modified = meta.modified().ok().and_then(|t| jiff::Timestamp::try_from(t).ok()).map(|t| t.to_string());
    let youtube_cookies =
        std::fs::read_to_string(path).map(|s| s.lines().filter(|l| !l.starts_with('#') && l.contains("youtube.com")).count()).unwrap_or(0);
    CookiesOut { present: true, bytes: meta.len(), modified, youtube_cookies }
}

async fn cookies(State(app): State<Arc<App>>, me: User) -> Result<Json<CookiesOut>, ApiError> {
    if !me.admin {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "only an administrator can see the cookies file"));
    }
    Ok(Json(cookies_status(&app.cookies)))
}

/// The body is the file: Netscape format, as a browser extension like "Get cookies.txt" exports it.
async fn cookies_put(State(app): State<Arc<App>>, _: Admin, body: String) -> Result<Json<CookiesOut>, ApiError> {
    let looks_right = body.lines().any(|l| !l.starts_with('#') && l.split('\t').count() == 7);
    if !looks_right {
        return Err(ApiError::bad_request("not a Netscape cookies file (tab-separated lines of 7 fields)"));
    }
    if !body.contains("youtube.com") {
        return Err(ApiError::bad_request("the file has no youtube.com cookies"));
    }
    let path = app.cookies.clone();
    let status = tokio::task::spawn_blocking(move || -> Result<CookiesOut, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("txt.tmp");
        // Created readable by the owner only (never briefly open to everyone): it signs in to YouTube.
        let _ = std::fs::remove_file(&tmp);
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
        std::io::Write::write_all(&mut open.open(&tmp).map_err(|e| e.to_string())?, body.replace('\0', "").as_bytes())
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        Ok(cookies_status(&path))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(ApiError::internal)?;
    // New cookies change what YouTube answers: the hold-off from the old answer no longer holds.
    crate::api::lift_holdoff(&app).await?;
    Ok(Json(status))
}

#[derive(Serialize)]
struct CookiesCheck {
    /// YouTube answered as to a signed-in account.
    signed_in: bool,
    /// What that means, or what YouTube said.
    message: String,
}

/// The "Liked videos" playlist only answers a signed-in account: one listing of it (one entry) tells whether
/// YouTube accepts the cookies, as TubeArchivist checks them before a reindex. Not while YouTube holds off.
const SIGNED_IN_PROBE: &str = "https://www.youtube.com/playlist?list=LL";

/// `POST /api/v1/settings/cookies/check`: are the cookies signed in, by one request to YouTube?
async fn cookies_check(State(app): State<Arc<App>>, _: Admin) -> Result<Json<CookiesCheck>, ApiError> {
    if !app.cookies.is_file() {
        return Ok(Json(CookiesCheck { signed_in: false, message: "There is no cookies file.".into() }));
    }
    if app.worker.status().blocked_until.is_some_and(|u| u > tubekeep_jobs::unix_now()) {
        return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "YouTube asked tubekeep to wait; check again after the pause"));
    }
    let sources = Arc::clone(&app.sources);
    let answer =
        tokio::task::spawn_blocking(move || sources.list(SIGNED_IN_PROBE, Some(1))).await.map_err(|e| ApiError::internal(e.to_string()))?;
    let set_aside = !app.cookies.is_file(); // yt-dlp found them stale and they were moved aside
    Ok(Json(match answer {
        Ok(_) => CookiesCheck { signed_in: true, message: "YouTube accepts these cookies (signed in).".into() },
        Err(_) if set_aside => CookiesCheck {
            signed_in: false,
            message: "YouTube no longer accepts these cookies (rotated by the browser they came from): they were set aside.".into(),
        },
        Err(e) => CookiesCheck { signed_in: false, message: format!("YouTube does not treat these cookies as signed in: {e}") },
    }))
}

async fn cookies_delete(State(app): State<Arc<App>>, _: Admin) -> Result<StatusCode, ApiError> {
    match std::fs::remove_file(&app.cookies) {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(StatusCode::NO_CONTENT),
        Err(e) => Err(ApiError::internal(e.to_string())),
    }
}

//! The files themselves: `/media/<id>` (the video, with Range: 206 / 416 / HEAD, by tower-http's
//! `ServeFile`) and `/thumb/<id>`. Paths come from the index, never from the request, and are checked to stay
//! inside the library.

use crate::auth::User;
use crate::{ApiError, App};
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse, Response};
use std::path::{Component, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use tubekeep_core::VideoId;

/// `rel` (from the index) under the library root, refusing anything that could leave it.
pub(crate) fn inside(app: &App, rel: &str) -> Result<PathBuf, ApiError> {
    let p = std::path::Path::new(rel);
    if p.components().all(|c| matches!(c, Component::Normal(_))) {
        Ok(app.library.root.join(p))
    } else {
        Err(ApiError::internal(format!("the index holds an unsafe path: {rel:?}")))
    }
}

pub(crate) async fn send(path: PathBuf, req: Request) -> Result<Response, ApiError> {
    if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
        return Err(ApiError::not_found("the file is missing from the library"));
    }
    let fixed = standard_type(&path);
    match ServeFile::new(path).oneshot(req).await {
        Ok(r) => {
            let mut r = r.map(Body::new).into_response();
            if let (Some(t), true) = (fixed, r.headers().contains_key(axum::http::header::CONTENT_TYPE)) {
                r.headers_mut().insert(axum::http::header::CONTENT_TYPE, axum::http::HeaderValue::from_static(t));
            }
            Ok(r)
        }
        Err(e) => Err(ApiError::internal(format!("reading the file: {e}"))),
    }
}

/// The registered type where the extension guess gives one browsers may refuse: `.m4a` is guessed as
/// `audio/m4a`, and yt-dlp's `.opus` is Opus in an Ogg container.
fn standard_type(path: &std::path::Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "m4a" => Some("audio/mp4"),
        "opus" | "ogg" => Some("audio/ogg"),
        "mka" => Some("audio/x-matroska"),
        "mkv" => Some("video/x-matroska"),
        _ => None,
    }
}

fn video_id(s: &str) -> Result<VideoId, ApiError> {
    s.parse().map_err(|_| ApiError::bad_request(format!("{s:?} is not a video id")))
}

pub async fn media(State(app): State<Arc<App>>, _: User, Path(id): Path<String>, req: Request) -> Result<Response, ApiError> {
    let id = video_id(&id)?;
    let rel = app
        .db(move |s| Ok(s.video(&id)?.and_then(|d| d.row.media)))
        .await?
        .ok_or_else(|| ApiError::not_found("no media for this video"))?;
    send(inside(&app, &rel)?, req).await
}

pub async fn thumb(State(app): State<Arc<App>>, _: User, Path(id): Path<String>, req: Request) -> Result<Response, ApiError> {
    let id = video_id(&id)?;
    let rel = app.db(move |s| Ok(s.video(&id)?.map(|d| d.thumb_rel()))).await?.ok_or_else(|| ApiError::not_found("no such video"))?;
    send(inside(&app, &rel)?, req).await.map(cached)
}

/// Pictures rarely change: the browser keeps them an hour (private: they sit behind a login), then asks
/// again with If-Modified-Since.
fn cached(mut r: Response) -> Response {
    if r.status().is_success() {
        r.headers_mut().insert(axum::http::header::CACHE_CONTROL, axum::http::HeaderValue::from_static("private, max-age=3600"));
    }
    r
}

/// A channel's picture, as Jellyfin names it in the channel folder: `poster` (the avatar) or `banner`
/// (fetched with the channel's first download or scan, or imported from TubeArchivist). 404 when there is none.
pub async fn channel_art(
    State(app): State<Arc<App>>,
    _: User,
    Path((id, kind)): Path<(String, String)>,
    req: Request,
) -> Result<Response, ApiError> {
    let file = match kind.as_str() {
        "poster" => "poster.jpg",
        "banner" => "banner.jpg",
        _ => return Err(ApiError::not_found("no such picture")),
    };
    let id: tubekeep_core::ChannelId = id.parse().map_err(|_| ApiError::not_found("no such channel"))?;
    let dir = app.db(move |s| s.channel_dir(&id)).await?.ok_or_else(|| ApiError::not_found("no such channel"))?;
    let path = inside(&app, &format!("{dir}/{file}"))?;
    if !path.is_file() {
        return Err(ApiError::not_found("no picture"));
    }
    send(path, req).await.map(cached)
}

#[cfg(test)]
mod tests {
    #[test]
    fn audio_files_get_the_registered_type() {
        use std::path::Path;
        assert_eq!(super::standard_type(Path::new("a/b [x].m4a")), Some("audio/mp4"));
        assert_eq!(super::standard_type(Path::new("a/b.OPUS")), Some("audio/ogg"));
        assert_eq!(super::standard_type(Path::new("a/b.mp4")), None);
    }
}

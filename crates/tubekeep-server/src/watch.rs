//! What the watch page reads besides the video itself, from the sidecars next to it: the timeline (chapters,
//! "most replayed" heatmap), comments, the live chat replay, and subtitles as WebVTT (`/subs/<id>/<lang>.vtt`).
//! Parsing lives in `tubekeep_files::player`; this module only finds the files and hands them out.

use crate::auth::User;
use crate::media::{inside, send};
use crate::{ApiError, App};
use axum::Json;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use tubekeep_files::player::{self, ChatMessage, Comment, Timeline};

/// `<channel dir>/<stem><suffix>` of a video in the index, as an absolute path inside the library.
pub(crate) async fn sidecar(app: &Arc<App>, id: &str, suffix: String) -> Result<PathBuf, ApiError> {
    let id = crate::api::parse_video(id)?;
    let rel = app
        .db(move |s| Ok(s.video(&id)?.map(|d| format!("{}/{}{suffix}", d.channel_dir, d.stem))))
        .await?
        .ok_or_else(|| ApiError::not_found("no such video in the library"))?;
    inside(app, &rel)
}

/// Reads and decompresses a sidecar off the async threads; `None` when it does not exist.
pub(crate) async fn read(path: PathBuf) -> Result<Option<Vec<u8>>, ApiError> {
    tokio::task::spawn_blocking(move || player::read_zst(&path))
        .await
        .map_err(|e| ApiError::internal(format!("file task: {e}")))?
        .map_err(|e| ApiError::internal(e.to_string()))
}

fn json(bytes: &[u8], what: &str) -> Result<Value, ApiError> {
    serde_json::from_slice(bytes).map_err(|e| ApiError::internal(format!("{what} is not valid JSON: {e}")))
}

/// Chapters and heatmap; both empty when the video has none (or its info.json is missing).
pub async fn timeline(State(app): State<Arc<App>>, _: User, Path(id): Path<String>) -> Result<Json<Timeline>, ApiError> {
    let path = sidecar(&app, &id, ".info.json.zst".into()).await?;
    Ok(Json(match read(path).await? {
        Some(b) => player::timeline(&json(&b, "the info.json")?),
        None => Timeline::default(),
    }))
}

/// Every kept comment, flat, in yt-dlp's order; `parent` threads the replies. Empty when none were kept.
pub async fn comments(State(app): State<Arc<App>>, _: User, Path(id): Path<String>) -> Result<Json<Vec<Comment>>, ApiError> {
    let path = sidecar(&app, &id, ".comments.json.zst".into()).await?;
    Ok(Json(match read(path).await? {
        Some(b) => player::comments(&json(&b, "the comments file")?),
        None => Vec::new(),
    }))
}

/// A stream's chat, sorted by its time in the video. Empty when the video has none.
pub async fn live_chat(State(app): State<Arc<App>>, _: User, Path(id): Path<String>) -> Result<Json<Vec<ChatMessage>>, ApiError> {
    let path = sidecar(&app, &id, ".live_chat.json.zst".into()).await?;
    Ok(Json(match read(path).await? {
        Some(b) => player::live_chat(&String::from_utf8_lossy(&b)),
        None => Vec::new(),
    }))
}

/// `en.vtt`, `pt-BR.auto.vtt`: a language tag, optionally `.auto`, then `.vtt`. Nothing else reaches the disk.
pub(crate) fn subtitle_label(file: &str) -> Option<&str> {
    let label = file.strip_suffix(".vtt")?;
    let lang = label.strip_suffix(".auto").unwrap_or(label);
    let ok = !lang.is_empty() && lang.len() <= 35 && lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then_some(label)
}

pub async fn subtitle(
    State(app): State<Arc<App>>,
    _: User,
    Path((id, file)): Path<(String, String)>,
    req: Request,
) -> Result<Response, ApiError> {
    let label = subtitle_label(&file)
        .ok_or_else(|| ApiError::bad_request(format!("{file:?} is not a subtitle name (like en.vtt or en.auto.vtt)")))?;
    let path = sidecar(&app, &id, format!(".{label}.vtt")).await?;
    send(path, req).await
}

#[cfg(test)]
mod tests {
    use super::subtitle_label;

    #[test]
    fn subtitle_names() {
        assert_eq!(subtitle_label("en.vtt"), Some("en"));
        assert_eq!(subtitle_label("pt-BR.auto.vtt"), Some("pt-BR.auto"));
        for bad in ["../x.vtt", "en.srt", ".vtt", "en/../../a.vtt", "en.auto.auto.vtt", "a b.vtt"] {
            assert_eq!(subtitle_label(bad), None, "{bad}");
        }
    }
}

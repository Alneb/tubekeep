//! The files themselves: `/media/<id>` (the video, with Range: 206 / 416 / HEAD, by tower-http's
//! `ServeFile`) and `/thumb/<id>`. Paths come from the index, never from the request, and are checked to stay
//! inside the library.

use crate::auth::User;
use crate::{ApiError, App};
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::response::{IntoResponse, Response};
use std::path::{Component, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use tubekeep_core::VideoId;
use tubekeep_files::Library;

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

/// `GET /api/v1/videos/<id>/file`: what the media file holds (container, size, codecs, what is bundled): the
/// reading kept in the index when it is of this very file (path and size), else ffprobe now (and kept), so it is
/// true after a rewrite too.
pub async fn file_info(State(app): State<Arc<App>>, _: User, Path(id): Path<String>) -> Result<Response, ApiError> {
    let id = video_id(&id)?;
    let key = id.clone();
    let rel = app
        .db(move |s| Ok(s.video(&key)?.and_then(|d| d.row.media)))
        .await?
        .ok_or_else(|| ApiError::not_found("no media for this video"))?;
    let path = inside(&app, &rel)?;
    if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
        return Err(ApiError::not_found("the file is missing from the library"));
    }
    // The kept reading when it is of this file; else ffprobe without holding a connection, then kept.
    let root = app.library.root.clone();
    let size = tubekeep_jobs::media_size(&root, &rel).map_err(ApiError::internal)?;
    let (key, at) = (id.clone(), rel.clone());
    let kept = app.db(move |s| Ok(tubekeep_jobs::media_info_kept(s, &key, &at, size))).await?;
    let json = match kept {
        Some(json) => json,
        None => {
            let (row, sum) = tokio::task::spawn_blocking(move || tubekeep_jobs::media_info_read(&root, &rel, size))
                .await
                .map_err(|e| ApiError::internal(format!("file task: {e}")))?
                .map_err(ApiError::internal)?;
            let json = row.info.clone();
            app.db(move |s| s.media_info_put(&id, &row, &sum, &tubekeep_files::now_rfc3339())).await?;
            json
        }
    };
    Ok(([(axum::http::header::CONTENT_TYPE, "application/json")], json).into_response())
}

#[derive(serde::Deserialize)]
pub struct ThumbQuery {
    /// A smaller copy for grids: 320 or 640 pixels wide. Without it, the file yt-dlp wrote.
    w: Option<u32>,
}

/// The widths offered: an avatar, and a card at 1× and at 2× pixel density. A closed set, so the cache stays bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Width {
    Avatar = 96,
    Small = 320,
    Large = 640,
}

impl Width {
    fn parse(w: u32) -> Result<Width, ApiError> {
        match w {
            96 => Ok(Width::Avatar),
            320 => Ok(Width::Small),
            640 => Ok(Width::Large),
            _ => Err(ApiError::bad_request(format!("picture width {w}: 96, 320 or 640"))),
        }
    }
}

pub async fn thumb(
    State(app): State<Arc<App>>,
    _: User,
    Path(id): Path<String>,
    Query(q): Query<ThumbQuery>,
    req: Request,
) -> Result<Response, ApiError> {
    let id = video_id(&id)?;
    let own = id.is_own();
    let path = thumb_file(&app, id, q.w).await?;
    send(path, req).await.map(|r| if own { changeable(r) } else { cached(r) })
}

/// The thumbnail of `id`: the file yt-dlp wrote, or its small copy `w` pixels wide (made now if missing).
pub(crate) async fn thumb_file(app: &Arc<App>, id: tubekeep_core::VideoId, w: Option<u32>) -> Result<PathBuf, ApiError> {
    let width = w.map(Width::parse).transpose()?;
    let key = id.clone();
    // One small query (where the files are), not the whole video: a grid asks for dozens of these at once.
    let rel = app
        .db(move |s| s.location(&key))
        .await?
        .map(|(dir, stem)| format!("{dir}/{stem}{}", tubekeep_files::names::THUMB_SUFFIX))
        .ok_or_else(|| ApiError::not_found("no such video"))?;
    let original = inside(app, &rel)?;
    Ok(match width {
        None => original,
        Some(w) => {
            let copy = thumb_copy(&app.library, id.as_str(), w);
            if w == Width::Large && ready(&copy).await {
                return Ok(copy);
            }
            tokio::task::spawn_blocking(move || small_copy(&original, &copy, w as u32))
                .await
                .map_err(|e| ApiError::internal(format!("thumbnail task: {e}")))?
        }
    })
}

/// A small copy is there: served as it is, without looking at the original. That one is on the library's disk,
/// which may be asleep or busy with a download, and a grid asks for dozens. Only for the sizes [`warm`] keeps: a
/// picture that changed gets its new copy there, in the pass after each run.
async fn ready(copy: &std::path::Path) -> bool {
    tokio::fs::try_exists(copy).await.unwrap_or(false)
}

/// Where the small copy of a video's thumbnail is kept.
fn thumb_copy(library: &Library, id: &str, w: Width) -> PathBuf {
    library.thumb_cache().join(format!("{id}-{}.jpg", w as u32))
}

/// Where the small copy of a channel's picture (`poster` or `banner`) is kept.
fn art_copy(library: &Library, id: &str, kind: &str, w: Width) -> PathBuf {
    library.thumb_cache().join("channels").join(format!("{id}-{kind}-{}.jpg", w as u32))
}

/// Makes the small copies a first visit would otherwise wait for: every card's thumbnail at 640 (what a card
/// asks for at any pixel density, as it is drawn about 360 pixels wide) and every channel's avatar at 96. Copies
/// already there and current are left alone, so a pass after the first only does the new videos. Newest videos
/// first, as the home page shows them. Says how many copies it made.
pub(crate) fn warm(library: &Library, store: &tubekeep_store::Store, stop: &dyn Fn() -> bool) -> Result<usize, String> {
    let (videos, channels) = store.picture_sources().map_err(|e| e.to_string())?;
    let mut made = 0;
    let mut make = |original: PathBuf, copy: PathBuf, w: Width| {
        let fresh = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        if let (Some(o), Some(c)) = (fresh(&original), fresh(&copy))
            && c >= o
        {
            return;
        }
        if small_copy(&original, &copy, w as u32) == copy {
            made += 1;
        }
    };
    for (id, dir, stem) in videos {
        if stop() {
            break;
        }
        let original = library.root.join(&dir).join(format!("{stem}{}", tubekeep_files::names::THUMB_SUFFIX));
        make(original, thumb_copy(library, &id, Width::Large), Width::Large);
    }
    for (id, dir) in channels {
        if stop() {
            break;
        }
        make(library.root.join(&dir).join("poster.jpg"), art_copy(library, &id, "poster", Width::Avatar), Width::Avatar);
    }
    Ok(made)
}

/// The cached copy `w` wide, made now when missing or older than the original. Whatever goes wrong (an odd
/// format, a full disk), the original is served instead: a grid never loses its picture to the cache.
fn small_copy(original: &std::path::Path, copy: &std::path::Path, w: u32) -> PathBuf {
    let modified = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    match (modified(original), modified(copy)) {
        (None, _) => return original.to_path_buf(), // missing: `send` says 404
        (Some(o), Some(c)) if c >= o => return copy.to_path_buf(),
        _ => {}
    }
    match shrink(original, copy, w) {
        Ok(()) => copy.to_path_buf(),
        Err(e) => {
            eprintln!("[thumb] {}: no small copy ({e}); serving the original", original.display());
            original.to_path_buf()
        }
    }
}

/// Writes `copy` (JPEG, quality 82): `w` wide, or the original's own size when that is no wider.
fn shrink(original: &std::path::Path, copy: &std::path::Path, w: u32) -> Result<(), String> {
    let img = image::ImageReader::open(original)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    // An original no wider than asked is kept at its own size, as a JPEG like every copy: without a copy, every
    // request would read and decode it again just to learn that.
    let small = if img.width() <= w {
        img.into_rgb8()
    } else {
        let h = (u64::from(img.height()) * u64::from(w) / u64::from(img.width())).max(1) as u32;
        img.resize_exact(w, h, image::imageops::FilterType::Triangle).into_rgb8()
    };
    let mut bytes = Vec::with_capacity(64 * 1024);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82).encode_image(&small).map_err(|e| e.to_string())?;
    write_aside(copy, &bytes)
}

/// `/thumb/<id>/at/<second>`: the picture at the start of a chapter, 320 wide, taken from the media file with ffmpeg
/// the first time and kept in the thumbnail cache. Only the seconds a chapter starts at (its `start_s`, rounded
/// down), so the cache stays bounded; two at a time, so a page of chapters does not keep the server busy.
pub async fn chapter_frame(
    State(app): State<Arc<App>>,
    user: User,
    Path((id, second)): Path<(String, u32)>,
    req: Request,
) -> Result<Response, ApiError> {
    static TURNS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let vid = video_id(&id)?;
    let copy = app.library.thumb_cache().join("chapters").join(format!("{}-{second}.jpg", vid.as_str()));
    if !ready(&copy).await {
        let timeline = crate::watch::timeline(State(Arc::clone(&app)), user, Path(id)).await?;
        if !timeline.chapters.iter().any(|c| c.start_s.max(0.0) as u32 == second) {
            return Err(ApiError::not_found("no chapter starts there"));
        }
        let rel = app
            .db(move |s| Ok(s.video(&vid)?.and_then(|d| d.row.media)))
            .await?
            .ok_or_else(|| ApiError::not_found("no media for this video"))?;
        let path = inside(&app, &rel)?;
        let _turn = TURNS.acquire().await.map_err(|e| ApiError::internal(e.to_string()))?;
        let to = copy.clone();
        tokio::task::spawn_blocking(move || frame(&path, second, &to))
            .await
            .map_err(|e| ApiError::internal(format!("picture task: {e}")))?
            .map_err(|e| ApiError::not_found(format!("no picture there: {e}")))?;
    }
    send(copy, req).await.map(cached)
}

/// Writes the frame a second after `second` (the cut itself is often black or a fade), else the one at it.
fn frame(video: &std::path::Path, second: u32, to: &std::path::Path) -> Result<(), String> {
    for at in [second.saturating_add(1), second] {
        let out = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-ss", &at.to_string(), "-i"])
            .arg(video)
            .args(["-map", "0:v:0", "-frames:v", "1", "-vf", "scale=320:-2", "-q:v", "5", "-c:v", "mjpeg", "-f", "image2pipe", "-"])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        if !out.stdout.is_empty() {
            return write_aside(to, &out.stdout);
        }
    }
    Err("the file has no picture at that moment".into())
}

/// The picture of a video still in the queue: YouTube's 320-wide one, fetched by the server the first time and
/// kept in the thumbnail cache. Only for queued ids, so this is no open proxy to YouTube's image server.
pub async fn queue_cover(State(app): State<Arc<App>>, _: User, Path(id): Path<String>, req: Request) -> Result<Response, ApiError> {
    let id = crate::api::parse_youtube(&id)?;
    let path = app.library.thumb_cache().join("queue").join(format!("{}.jpg", id.as_str()));
    if !path.is_file() {
        let key = id.clone();
        let queued = app.db(move |s| Ok(s.queue_get(&key)?.is_some())).await?;
        if !queued {
            return Err(ApiError::not_found("not in the queue"));
        }
        let sources = Arc::clone(&app.sources);
        let url = format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", id.as_str());
        let to = path.clone();
        tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
            let bytes = sources
                .thumbnail(&url)
                .map_err(|e| ApiError::internal(format!("fetching the cover: {e}")))?
                .ok_or_else(|| ApiError::not_found("YouTube has no picture for it"))?;
            write_aside(&to, &bytes).map_err(ApiError::internal)
        })
        .await
        .map_err(|e| ApiError::internal(format!("cover task: {e}")))??;
    }
    send(path, req).await.map(cached)
}

/// Writes `bytes` beside `path`, then renames: two requests at once never serve half a file. The temporary name
/// is unique per write (a grid asks for the same picture twice at once: 1x and 2x, a re-render).
fn write_aside(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = path.parent().ok_or("no cache folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("t");
    let tmp = dir.join(format!(".{name}.{}.{n}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Pictures rarely change (a refresh may bring a new thumbnail): the browser uses its copy for a day without
/// asking (private: they sit behind a login), and for a week after that still shows it at once while asking again
/// in the background (an unchanged picture answers 304, no bytes).
fn cached(mut r: Response) -> Response {
    if r.status().is_success() {
        r.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, max-age=86400, stale-while-revalidate=604800"),
        );
    }
    r
}

/// The user may change the picture of an own video or channel at any moment: the browser asks each time (304 when it is
/// the same).
fn changeable(mut r: Response) -> Response {
    r.headers_mut().insert(axum::http::header::CACHE_CONTROL, axum::http::HeaderValue::from_static("private, no-cache"));
    r
}

/// A channel's picture, as Jellyfin names it in the channel folder: `poster` (the avatar) or `banner`
/// (fetched with the channel's first download or scan, or imported from TubeArchivist). 404 when there is none.
pub async fn channel_art(
    State(app): State<Arc<App>>,
    _: User,
    Path((id, kind)): Path<(String, String)>,
    Query(q): Query<ThumbQuery>,
    req: Request,
) -> Result<Response, ApiError> {
    let width = q.w.map(Width::parse).transpose()?;
    let file = match kind.as_str() {
        "poster" => "poster.jpg",
        "banner" => "banner.jpg",
        _ => return Err(ApiError::not_found("no such picture")),
    };
    let id: tubekeep_core::ChannelId = id.parse().map_err(|_| ApiError::not_found("no such channel"))?;
    let keep: fn(Response) -> Response = if id.is_own() { changeable } else { cached };
    let key = id.clone();
    let dir = app.db(move |s| s.channel_dir(&key)).await?.ok_or_else(|| ApiError::not_found("no such channel"))?;
    let path = inside(&app, &format!("{dir}/{file}"))?;
    if let Some(w) = width {
        let copy = art_copy(&app.library, id.as_str(), &kind, w);
        if kind == "poster" && w == Width::Avatar && ready(&copy).await {
            return send(copy, req).await.map(keep);
        }
    }
    if !path.is_file() {
        return Err(ApiError::not_found("no picture"));
    }
    let path = match width {
        None => path,
        Some(w) => {
            let copy = art_copy(&app.library, id.as_str(), &kind, w);
            tokio::task::spawn_blocking(move || small_copy(&path, &copy, w as u32))
                .await
                .map_err(|e| ApiError::internal(format!("picture task: {e}")))?
        }
    };
    send(path, req).await.map(keep)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_small_copy_is_made_once_and_kept() {
        let dir = tempfile::tempdir().expect("tmp");
        let original = dir.path().join("v.png");
        image::RgbImage::from_pixel(1280, 720, image::Rgb([200, 30, 30])).save(&original).expect("png");
        let copy = dir.path().join("cache/v-320.jpg");
        assert_eq!(super::small_copy(&original, &copy, 320), copy);
        let img = image::open(&copy).expect("jpeg");
        assert_eq!((img.width(), img.height()), (320, 180));
        let made = std::fs::metadata(&copy).and_then(|m| m.modified()).expect("mtime");
        assert_eq!(super::small_copy(&original, &copy, 320), copy);
        assert_eq!(std::fs::metadata(&copy).and_then(|m| m.modified()).expect("mtime"), made, "not made again");
        // An original narrower than asked is kept at its size (as a JPEG, so it is not decoded on every request).
        let tiny = dir.path().join("t.png");
        image::RgbImage::new(200, 100).save(&tiny).expect("png");
        let tiny_copy = dir.path().join("cache/t-320.jpg");
        assert_eq!(super::small_copy(&tiny, &tiny_copy, 320), tiny_copy);
        let img = image::open(&tiny_copy).expect("jpeg");
        assert_eq!((img.width(), img.height()), (200, 100));
        // An unreadable one too.
        let bad = dir.path().join("b.jpg");
        std::fs::write(&bad, b"not a picture").expect("write");
        assert_eq!(super::small_copy(&bad, &dir.path().join("cache/b-320.jpg"), 320), bad);
    }

    #[test]
    fn audio_files_get_the_registered_type() {
        use std::path::Path;
        assert_eq!(super::standard_type(Path::new("a/b [x].m4a")), Some("audio/mp4"));
        assert_eq!(super::standard_type(Path::new("a/b.OPUS")), Some("audio/ogg"));
        assert_eq!(super::standard_type(Path::new("a/b.mp4")), None);
    }
}

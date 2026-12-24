//! API v1 (`/api/v1/*`). JSON in and out, snake_case, documented in `docs/API.md`. The shapes here are the
//! contract with the UI and the extension, so they are separate types from the store's rows.

use crate::auth::{Admin, User};
use crate::worker::{Status, Task};
use crate::{ApiError, App};
use axum::extract::{Path, Query as Q, State};
use axum::http::StatusCode;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::sync::Arc;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};
use tubekeep_core::query::{Query, Scope};
use tubekeep_core::watch::QueueState;
use tubekeep_core::{Availability, ChannelId, Keep, Target, VideoId, VideoKind, YtVideoId, parse_target};
use tubekeep_files::{HistoryLine, now_rfc3339};
use tubekeep_store::{Added, ChannelRow, QueueItem, Sort, VideoFilter, VideoRow};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/me", get(me))
        .route("/stats", get(stats))
        .route("/stats/library", get(library_stats))
        .route("/files/big", get(big_files).post(big_files_queue))
        .route("/videos", get(videos))
        .route("/videos/{id}", get(video).delete(crate::delete::video_delete))
        .route("/videos/{id}/progress", post(progress))
        .route("/videos/{id}/watched", put(watched))
        .route("/videos/{id}/later", put(later))
        .route("/videos/{id}/refresh", put(refresh_queue))
        .route("/videos/{id}/file", get(crate::media::file_info))
        .route("/videos/{id}/timeline", get(crate::watch::timeline))
        .route("/videos/{id}/comments", get(crate::watch::comments))
        .route("/videos/{id}/live_chat", get(crate::watch::live_chat))
        .route("/continue", get(continue_watching))
        .route("/mine", get(mine))
        .route("/history", get(history))
        .route("/suggest", get(suggest))
        .route("/later", get(later_list))
        .route("/search", get(search))
        .route("/channels", get(channels))
        .route("/channels/{id}", get(channel))
        .route("/queue", get(queue).post(queue_add).delete(queue_clear))
        .route("/queue/{id}", delete(queue_remove))
        .route("/queue/{id}/retry", post(queue_retry))
        .route("/queue/{id}/now", post(queue_now))
        .route("/queue/{id}/ignore", post(queue_ignore))
        .route("/tasks", get(tasks))
        .route("/problems", get(problems))
        .route("/background", get(background))
        .route("/tasks/download", post(task_download))
        .route("/tasks/refresh", post(task_refresh))
        .route("/tasks/stop", post(task_stop))
        .route("/tasks/holdoff", axum::routing::delete(task_holdoff_lift))
        .route("/events", get(events))
        .route("/schedule", get(schedule))
}

// ---- shapes ----

/// A video in a list.
#[derive(Debug, Serialize)]
pub struct Card {
    pub id: VideoId,
    pub title: String,
    pub channel_id: ChannelId,
    pub channel_name: String,
    pub upload_date: Option<String>,
    pub duration_s: Option<u64>,
    pub kind: VideoKind,
    pub availability: Availability,
    pub keep: String,
    /// `None` when the media file is missing (metadata-only entry).
    pub media_url: Option<String>,
    /// The file is sound only (an audio-only download): no picture to show.
    pub audio: bool,
    pub thumb_url: String,
    /// The media file's size, picture height and video codec; `None` until the file has been read.
    pub bytes: Option<u64>,
    pub height: Option<u32>,
    pub vcodec: Option<String>,
}

impl From<VideoRow> for Card {
    fn from(r: VideoRow) -> Card {
        let (bytes, height, vcodec) = r.file.map_or((None, None, None), |f| (Some(f.bytes), f.height, f.vcodec));
        Card {
            bytes,
            height,
            vcodec,
            media_url: r.media.as_ref().map(|_| format!("/media/{}", r.id)),
            audio: r.media.as_deref().and_then(|m| m.rsplit_once('.')).is_some_and(|(_, ext)| tubekeep_files::AUDIO_EXTS.contains(&ext)),
            thumb_url: format!("/thumb/{}", r.id),
            keep: r.keep.to_code(),
            id: r.id,
            title: r.title,
            channel_id: r.channel_id,
            channel_name: r.channel_name,
            upload_date: r.upload_date,
            duration_s: r.duration_s,
            kind: r.kind,
            availability: r.availability,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Channel {
    pub id: ChannelId,
    pub name: String,
    pub handle: Option<String>,
    pub videos: usize,
    pub latest: Option<String>,
}

impl From<ChannelRow> for Channel {
    fn from(c: ChannelRow) -> Channel {
        Channel { id: c.id, name: c.name, handle: c.handle, videos: c.videos, latest: c.latest }
    }
}

#[derive(Debug, Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
    pub page: usize,
    pub size: usize,
}

/// `?page=` (from 1) and `?size=` (1–200, default 48).
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Paging {
    page: Option<usize>,
    size: Option<usize>,
}

impl Paging {
    fn resolve(self) -> (usize, usize) {
        (self.page.unwrap_or(1).max(1), self.size.unwrap_or(48).clamp(1, 200))
    }
}

fn page<T, U: From<T>>(p: tubekeep_store::Page<T>, (page, size): (usize, usize)) -> Page<U> {
    Page { items: p.items.into_iter().map(U::from).collect(), total: p.total, page, size }
}

pub(crate) fn parse_video(s: &str) -> Result<VideoId, ApiError> {
    s.parse().map_err(|_| ApiError::bad_request(format!("{s:?} is not a video id")))
}

/// A video YouTube knows: the queue and the refresh take no other.
pub(crate) fn parse_youtube(s: &str) -> Result<YtVideoId, ApiError> {
    s.parse().map_err(|e: tubekeep_core::IdError| ApiError::bad_request(e.to_string()))
}

// ---- handlers ----

async fn me(user: User) -> Json<User> {
    Json(user)
}

#[derive(Serialize)]
struct StatsOut {
    videos: usize,
    channels: usize,
    shorts: usize,
    live: usize,
    gone: usize,
    seconds: u64,
    queue_pending: usize,
    queue_failed: usize,
}

#[derive(serde::Serialize)]
struct ScheduleOut {
    upcoming: crate::schedule::Upcoming,
    /// The refresh running now, or the last one (with its end).
    last_refresh: Option<tubekeep_jobs::RefreshReport>,
    /// What a refresh starting now would take, per group.
    due_now: tubekeep_jobs::Groups,
    /// Videos lacking subtitle tracks or comments the settings want: the "missing" group's whole size.
    missing: tubekeep_store::MissingTotals,
    /// The nightly limits: subtitle fetches and deeper comment passes per refresh.
    subtitles_per_night: usize,
    slow_per_night: usize,
    comment_passes_per_night: u32,
}

/// `GET /api/v1/schedule`: what runs next and when, and how the refresh is going (or went), in numbers.
async fn schedule(State(app): State<Arc<App>>, _: User) -> Result<Json<ScheduleOut>, ApiError> {
    let lib = Arc::clone(&app);
    let settings = tokio::task::spawn_blocking(move || lib.library.load_settings())
        .await
        .map_err(|e| ApiError::internal(format!("settings task: {e}")))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let plan = tubekeep_jobs::Schedule::from_limits(&settings.schedule.refresh);
    let deep = settings.downloads.comments.deep_per_night;
    let (upcoming, candidates, missing) =
        app.db(move |s| Ok((crate::schedule::upcoming_now(s, &settings)?, s.refresh_candidates()?, s.missing_totals()?))).await?;
    let mut due_now = tubekeep_jobs::Groups::default();
    for (_, why) in tubekeep_jobs::due(&candidates, tubekeep_jobs::unix_now(), &plan) {
        due_now.add(why);
    }
    Ok(Json(ScheduleOut {
        upcoming,
        last_refresh: app.worker.status().refresh,
        due_now,
        missing,
        subtitles_per_night: plan.subtitles_per_night,
        slow_per_night: plan.slow_per_night,
        comment_passes_per_night: deep,
    }))
}

#[derive(Serialize)]
struct LibraryStatsOut {
    #[serde(flatten)]
    stats: tubekeep_store::LibraryStats,
    missing: tubekeep_store::MissingTotals,
}

/// `GET /api/v1/stats/library`: the Statistics page.
async fn library_stats(State(app): State<Arc<App>>, _: User) -> Result<Json<LibraryStatsOut>, ApiError> {
    let (stats, missing) = app.db(|s| Ok((s.library_stats()?, s.missing_totals()?))).await?;
    Ok(Json(LibraryStatsOut { stats, missing }))
}

#[derive(Deserialize)]
struct BigQuery {
    /// Files whose smaller side is above this (default: the long-video limit of the settings, else 1080).
    above: Option<u32>,
    min_gib: Option<f64>,
    min_minutes: Option<u64>,
}

#[derive(Serialize)]
struct BigOut {
    above: u32,
    files: Vec<tubekeep_store::BigFile>,
    bytes: u64,
    /// Videos whose file details are not read yet (they cannot be judged).
    unread: u64,
}

async fn big_list(app: &Arc<App>, q: BigQuery) -> Result<BigOut, ApiError> {
    let lib = Arc::clone(app);
    let settings = tokio::task::spawn_blocking(move || lib.library.load_settings())
        .await
        .map_err(|e| ApiError::internal(format!("settings task: {e}")))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let above =
        q.above.unwrap_or(if settings.downloads.long_video_max_height > 0 { settings.downloads.long_video_max_height } else { 1080 });
    let min_bytes = (q.min_gib.unwrap_or(2.0).max(0.0) * f64::from(1u32 << 30)) as u64;
    let min_seconds = q.min_minutes.unwrap_or(0) * 60;
    // Only the count of unread files: the whole library summary (the page reads it already) was computed again here.
    let (files, unread) = app.db(move |s| Ok((s.big_files(above, min_bytes, min_seconds)?, s.media_info_missing()?.len() as u64))).await?;
    let bytes = files.iter().map(|f| f.bytes).sum();
    Ok(BigOut { above, files, bytes, unread })
}

/// `GET /api/v1/files/big?above=1080&min_gib=2&min_minutes=0`: kept files bigger than they need to be.
async fn big_files(State(app): State<Arc<App>>, _: Admin, Q(q): Q<BigQuery>) -> Result<Json<BigOut>, ApiError> {
    Ok(Json(big_list(&app, q).await?))
}

/// `POST` with the same query: queues every one of them for a replacement at most `above` high (the media file
/// only; every sidecar stays). The downloads run as usual, one at a time, at the queue's pace.
async fn big_files_queue(State(app): State<Arc<App>>, admin: Admin, Q(q): Q<BigQuery>) -> Result<Json<serde_json::Value>, ApiError> {
    let list = big_list(&app, q).await?;
    let (above, who) = (list.above, admin.0.name.clone());
    let ids: Vec<(YtVideoId, String, String)> =
        list.files.into_iter().filter(|f| !f.queued).filter_map(|f| Some((f.id.parse().ok()?, f.title, f.channel_name))).collect();
    let n = app
        .db(move |s| {
            let mut n = 0;
            for (id, title, channel_name) in ids {
                // A video already waiting in the queue (a download, a retry) is left as it is.
                if s.queue_get(&id)?.is_some() {
                    continue;
                }
                let keep = s.video(&id)?.map_or(tubekeep_core::Keep::Archive, |d| d.row.keep);
                let item = QueueItem {
                    title,
                    channel_name,
                    replace_height: Some(above),
                    ..QueueItem::pending(id, keep, false, now_rfc3339(), Some(who.clone()))
                };
                n += usize::from(s.queue_put(&item, true)?);
            }
            Ok(n)
        })
        .await?;
    Ok(Json(serde_json::json!({ "queued": n, "above": above })))
}

async fn stats(State(app): State<Arc<App>>, _: User) -> Result<Json<StatsOut>, ApiError> {
    let s = app.db(|s| s.stats()).await?;
    Ok(Json(StatsOut {
        videos: s.videos,
        channels: s.channels,
        shorts: s.shorts,
        live: s.live,
        gone: s.gone,
        seconds: s.seconds,
        queue_pending: s.queue_pending,
        queue_failed: s.queue_failed,
    }))
}

#[derive(Deserialize)]
struct ListParams {
    channel: Option<String>,
    kind: Option<String>,
    /// `true`: only gone videos; `false`: only served ones.
    gone: Option<bool>,
    /// `true`: only what the asking user watched; `false`: only what they did not.
    watched: Option<bool>,
    /// newest (default), oldest, added, title, longest, shortest.
    sort: Option<String>,
    page: Option<usize>,
    size: Option<usize>,
}

/// The library, newest first, narrowed by channel / kind / gone / watched, in another order on request.
async fn videos(State(app): State<Arc<App>>, user: User, Q(p): Q<ListParams>) -> Result<Json<Page<Card>>, ApiError> {
    let channel_id = p
        .channel
        .as_deref()
        .map(|c| c.parse::<ChannelId>().map_err(|_| ApiError::bad_request(format!("{c:?} is not a channel id"))))
        .transpose()?;
    let kind = p
        .kind
        .as_deref()
        .map(|k| VideoKind::parse(k).ok_or_else(|| ApiError::bad_request(format!("kind must be video, short or live, not {k:?}"))))
        .transpose()?;
    let sort = p
        .sort
        .as_deref()
        .map(|o| {
            Sort::parse(o)
                .ok_or_else(|| ApiError::bad_request(format!("sort must be newest, oldest, added, title, longest or shortest, not {o:?}")))
        })
        .transpose()?
        .unwrap_or_default();
    let watched = p.watched.map(|w| (user.name.clone(), w));
    let f = VideoFilter { channel_id, kind, served: p.gone.map(|g| !g), watched, sort, ..VideoFilter::default() };
    let paging = Paging { page: p.page, size: p.size }.resolve();
    let (n, size) = paging;
    let rows = app.db(move |s| s.find_videos(&f, (n - 1) * size, size)).await?;
    Ok(Json(page(rows, paging)))
}

#[derive(Serialize)]
pub(crate) struct Subtitle {
    pub(crate) lang: String,
    pub(crate) auto: bool,
    /// WebVTT for the player (404 when only the original could be kept).
    pub(crate) url: String,
}

#[derive(Serialize)]
struct Mine {
    position_s: f64,
    watched_at: Option<String>,
}

#[derive(Serialize)]
struct SponsorBlock {
    fetched_at: String,
    segments: serde_json::Value,
}

#[derive(Serialize)]
struct VotesOut {
    fetched_at: String,
    likes: u64,
    dislikes: u64,
    rating: f64,
}

#[derive(Serialize)]
pub(crate) struct Full {
    #[serde(flatten)]
    pub(crate) card: Card,
    pub(crate) description: String,
    tags: Vec<String>,
    language: Option<String>,
    channel_handle: Option<String>,
    pub(crate) subtitles: Vec<Subtitle>,
    pub(crate) has_comments: bool,
    pub(crate) has_live_chat: bool,
    added_at: String,
    availability_since: Option<String>,
    /// The asking user's progress.
    me: Mine,
    /// On the asking user's Watch later list.
    later: bool,
    /// The playlists (YouTube's and the asker's own) that hold this video.
    playlists: Vec<PlaylistRef>,
    sponsorblock: Option<SponsorBlock>,
    votes: Option<VotesOut>,
    history: Vec<HistoryLine>,
    /// YouTube's counts as of the last download or refresh (the saved info.json).
    counts: Counts,
    /// When the refresh last looked at it (unix; null: not since the download), and whether it waits in the queue.
    refresh: RefreshState,
}

#[derive(Serialize, Default)]
struct Counts {
    views: Option<u64>,
    likes: Option<u64>,
    comments: Option<u64>,
}

#[derive(Serialize)]
struct RefreshState {
    checked_at: Option<i64>,
    queued: bool,
}

/// The counts in a video's saved info.json; none when it cannot be read.
fn counts_of(root: &std::path::Path, channel_dir: &str, stem: &str) -> Counts {
    let path = root.join(channel_dir).join(format!("{stem}.info.json.zst"));
    let Ok(Some(bytes)) = tubekeep_files::player::read_zst(&path) else { return Counts::default() };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return Counts::default() };
    let n = |k: &str| v.get(k).and_then(serde_json::Value::as_u64);
    Counts { views: n("view_count"), likes: n("like_count"), comments: n("comment_count") }
}

async fn video(State(app): State<Arc<App>>, user: User, Path(id): Path<String>) -> Result<Json<Full>, ApiError> {
    let id = parse_video(&id)?;
    full(&app, id, Some(user.name)).await?.map(Json).ok_or_else(|| ApiError::not_found("no such video in the library"))
}

/// The watch page's video: for `user`, or (`None`, a share page) for nobody: no progress, lists or history.
pub(crate) async fn full(app: &Arc<App>, id: VideoId, user: Option<String>) -> Result<Option<Full>, ApiError> {
    let full = app
        .db(move |s| {
            let Some(d) = s.video(&id)? else { return Ok(None) };
            let (mine, later, lists, history) = match &user {
                Some(u) => (s.user_video(u, &id)?, s.is_later(u, &id)?, s.playlists_with(u, &id)?, s.history(&id)?),
                None => (None, false, Vec::new(), Vec::new()),
            };
            let sb = s.sponsorblock_get(&id)?;
            let votes = s.votes_get(&id)?;
            let refresh = s.refresh_state(&id)?;
            Ok(Some((d, mine, later, lists, sb, votes, history, refresh)))
        })
        .await?;
    let Some((d, mine, later, lists, sb, votes, history, (checked_at, queued))) = full else {
        return Ok(None);
    };
    let (root, dir, stem) = (app.library.root.clone(), d.channel_dir.clone(), d.stem.clone());
    let counts = tokio::task::spawn_blocking(move || counts_of(&root, &dir, &stem)).await.unwrap_or_default();
    let vid = d.row.id.to_string();
    Ok(Some(Full {
        card: Card::from(d.row),
        description: d.description,
        tags: d.tags,
        language: d.language,
        channel_handle: d.channel_handle,
        subtitles: d
            .subtitles
            .into_iter()
            .map(|(lang, auto)| Subtitle { url: format!("/subs/{vid}/{lang}{}.vtt", if auto { ".auto" } else { "" }), lang, auto })
            .collect(),
        has_comments: d.has_comments,
        has_live_chat: d.has_live_chat,
        added_at: d.added_at,
        availability_since: d.availability_since,
        later,
        playlists: lists.into_iter().map(|(id, title)| PlaylistRef { id, title }).collect(),
        me: mine.map_or(Mine { position_s: 0.0, watched_at: None }, |m| Mine { position_s: m.position_s, watched_at: m.watched_at }),
        sponsorblock: sb.map(|(fetched_at, json)| SponsorBlock {
            fetched_at,
            segments: serde_json::from_str(&json).unwrap_or(serde_json::Value::Null),
        }),
        votes: votes.map(|v| VotesOut { fetched_at: v.fetched_at, likes: v.likes, dislikes: v.dislikes, rating: v.rating }),
        history,
        counts,
        refresh: RefreshState { checked_at, queued },
    }))
}

#[derive(Deserialize)]
struct ProgressIn {
    position_s: f64,
}

#[derive(Serialize)]
struct ProgressOut {
    /// This position made the video count as watched.
    watched: bool,
}

async fn progress(
    State(app): State<Arc<App>>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<ProgressIn>,
) -> Result<Json<ProgressOut>, ApiError> {
    let id = parse_video(&id)?;
    if !b.position_s.is_finite() || b.position_s < 0.0 {
        return Err(ApiError::bad_request("position_s must be a non-negative number of seconds"));
    }
    let watched = app.db(move |s| s.save_progress(&user.name, &id, b.position_s, &now_rfc3339())).await?;
    Ok(Json(ProgressOut { watched }))
}

#[derive(Deserialize)]
struct WatchedIn {
    watched: bool,
}

async fn watched(
    State(app): State<Arc<App>>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<WatchedIn>,
) -> Result<StatusCode, ApiError> {
    let id = parse_video(&id)?;
    app.db(move |s| s.set_watched(&user.name, &id, b.watched, &now_rfc3339())).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn continue_watching(State(app): State<Arc<App>>, user: User) -> Result<Json<Vec<Card>>, ApiError> {
    let rows = app.db(move |s| s.continue_watching(&user.name, 24)).await?;
    Ok(Json(rows.into_iter().map(Card::from).collect()))
}

#[derive(Deserialize)]
struct SuggestIn {
    q: String,
}

#[derive(Serialize)]
struct Suggestion {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct SuggestOut {
    channels: Vec<Suggestion>,
    videos: Vec<Suggestion>,
}

/// While typing in the search box: up to 5 channels and 8 video titles (the last word a prefix).
async fn suggest(State(app): State<Arc<App>>, _: User, Q(p): Q<SuggestIn>) -> Result<Json<SuggestOut>, ApiError> {
    let text: String = p.q.chars().take(200).collect();
    if text.trim().chars().count() < 2 {
        return Ok(Json(SuggestOut { channels: vec![], videos: vec![] }));
    }
    let tubekeep_store::Suggestions { channels: c, videos: v } = app.db(move |s| s.suggest(&text, 5, 8)).await?;
    let list = |l: Vec<(String, String)>| l.into_iter().map(|(id, name)| Suggestion { id, name }).collect();
    Ok(Json(SuggestOut { channels: list(c), videos: list(v) }))
}

#[derive(Serialize)]
struct PlaylistRef {
    id: String,
    title: String,
}

#[derive(Deserialize)]
struct LaterIn {
    later: bool,
}

/// `{"later": true|false}`: puts the video on the asking user's Watch later list, or takes it off.
#[derive(Deserialize)]
struct QueueIn {
    queued: bool,
}

/// Puts the video in the next refresh's queue (or takes it out). Administrators only: a refresh asks YouTube.
async fn refresh_queue(
    State(app): State<Arc<App>>,
    _: Admin,
    Path(id): Path<String>,
    Json(b): Json<QueueIn>,
) -> Result<StatusCode, ApiError> {
    let id = parse_youtube(&id)?;
    let found = app
        .db(move |s| {
            if s.location(&id)?.is_none() {
                return Ok(false);
            }
            s.refresh_ask(&id, b.queued, tubekeep_jobs::unix_now())?;
            Ok(true)
        })
        .await?;
    if !found {
        return Err(ApiError::not_found("no such video in the library"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn later(State(app): State<Arc<App>>, user: User, Path(id): Path<String>, Json(b): Json<LaterIn>) -> Result<StatusCode, ApiError> {
    let id = parse_video(&id)?;
    app.db(move |s| s.set_later(&user.name, &id, b.later, &now_rfc3339())).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The asking user's Watch later list, oldest first.
async fn later_list(State(app): State<Arc<App>>, user: User, Q(p): Q<Paging>) -> Result<Json<Page<Card>>, ApiError> {
    let (page, size) = p.resolve();
    let offset = u32::try_from((page - 1) * size).unwrap_or(u32::MAX);
    let (rows, total) = app.db(move |s| s.watch_later(&user.name, offset, size as u32)).await?;
    Ok(Json(Page { items: rows.into_iter().map(Card::from).collect(), total, page, size }))
}

/// The asking user's history: what they played or marked watched, most recent first.
async fn history(State(app): State<Arc<App>>, user: User, Q(p): Q<Paging>) -> Result<Json<Page<Card>>, ApiError> {
    let (page, size) = p.resolve();
    let offset = u32::try_from((page - 1) * size).unwrap_or(u32::MAX);
    let (rows, total) = app.db(move |s| s.watch_history(&user.name, offset, size as u32)).await?;
    Ok(Json(Page { items: rows.into_iter().map(Card::from).collect(), total, page, size }))
}

#[derive(Deserialize)]
struct Ids {
    /// Comma-separated video ids (at most 200).
    ids: String,
}

/// The asking user's progress and watched state for a page of cards: `{id: {position_s, watched_at}}`.
/// Cards stay user-independent (cacheable); the UI overlays this.
async fn mine(State(app): State<Arc<App>>, user: User, Q(p): Q<Ids>) -> Result<Json<std::collections::BTreeMap<String, Mine>>, ApiError> {
    let ids = p.ids.split(',').filter(|s| !s.is_empty()).map(parse_video).collect::<Result<Vec<_>, _>>()?;
    if ids.len() > 200 {
        return Err(ApiError::bad_request("at most 200 ids"));
    }
    let rows = app.db(move |s| s.user_videos(&user.name, &ids)).await?;
    Ok(Json(rows.into_iter().map(|(id, m)| (id.to_string(), Mine { position_s: m.position_s, watched_at: m.watched_at })).collect()))
}

#[derive(Deserialize)]
struct SearchParams {
    q: String,
    page: Option<usize>,
    size: Option<usize>,
}

#[derive(Serialize)]
struct SearchOut {
    scope: Scope,
    videos: Option<Page<Card>>,
    channels: Option<Page<Channel>>,
    playlists: Option<Page<crate::playlists::PlaylistOut>>,
    /// `full:`: subtitle lines, each with its video and where in it.
    transcripts: Option<Page<CueOut>>,
    /// Parts of the query that were understood but not used, and scopes that have nothing to search yet.
    notes: Vec<String>,
}

#[derive(Serialize)]
struct CueOut {
    video: Card,
    /// Seconds into the video.
    start_s: f64,
    text: String,
    lang: String,
    auto: bool,
}

impl From<tubekeep_store::CueHit> for CueOut {
    fn from(h: tubekeep_store::CueHit) -> CueOut {
        #[allow(clippy::cast_precision_loss)]
        let start_s = h.start_ms as f64 / 1000.0;
        CueOut { video: Card::from(h.video), start_s, text: h.text, lang: h.lang, auto: h.auto }
    }
}

/// TubeArchivist's search syntax (`video:`, `channel:`, `full:`… and `key:value`), see `tubekeep_core::query`.
async fn search(State(app): State<Arc<App>>, user: User, Q(p): Q<SearchParams>) -> Result<Json<SearchOut>, ApiError> {
    let q = Query::parse(&p.q);
    let paging = Paging { page: p.page, size: p.size }.resolve();
    let (n, size) = paging;
    let offset = (n - 1) * size;
    let scope = q.scope();
    let mut notes = q.ignored.clone();
    match scope {
        Scope::Channel if q.active.is_some() => notes.push("active: is not known for channels yet".into()),
        _ => {}
    }
    if q.subscribed.is_some() && !matches!(scope, Scope::All | Scope::Channel) {
        notes.push("subscribed: is for channels".into());
    }
    let want_videos = matches!(scope, Scope::All | Scope::Video);
    let want_channels = matches!(scope, Scope::All | Scope::Channel);
    let want_playlists = matches!(scope, Scope::Playlist);
    let want_cues = matches!(scope, Scope::Full);
    let cue_filter = tubekeep_store::CueFilter {
        terms: q.terms.clone(),
        lang: q.lang.clone(),
        auto: q.source.map(|s| s == tubekeep_core::query::SubtitleFilter::Auto),
        channel_words: q.channel.clone(),
    };
    let filter = VideoFilter::from_query(&q);
    let terms = q.terms.clone();
    let subscribed = q.subscribed;
    let (videos, channels, playlists, cues, building) = app
        .db(move |s| {
            let v = if want_videos && (!filter.terms.is_empty() || filter != VideoFilter::default()) {
                Some(s.find_videos(&filter, offset, size)?)
            } else {
                None
            };
            let c = if !want_channels || (terms.is_empty() && subscribed.is_none()) {
                None
            } else if let Some(want) = subscribed {
                // Few channels: filter them all, then page.
                let subs: std::collections::HashSet<String> = s.sub_list()?.into_iter().map(|x| x.id).collect();
                let all = s.find_channels(&terms, 0, usize::MAX >> 1)?;
                let kept: Vec<_> = all.items.into_iter().filter(|c| subs.contains(c.id.as_str()) == want).collect();
                Some(tubekeep_store::Page { total: kept.len(), items: kept.into_iter().skip(offset).take(size).collect() })
            } else {
                Some(s.find_channels(&terms, offset, size)?)
            };
            let p = if want_playlists {
                // Every word somewhere in the title, the channel's name or the description, case ignored.
                let words: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
                let found: Vec<_> = s
                    .playlists(&user.name)?
                    .into_iter()
                    .filter(|p| {
                        let text = format!("{} {} {}", p.title, p.channel_name.as_deref().unwrap_or(""), p.description).to_lowercase();
                        words.iter().all(|w| text.contains(w.as_str()))
                    })
                    .collect();
                Some(tubekeep_store::Page { total: found.len(), items: found.into_iter().skip(offset).take(size).collect() })
            } else {
                None
            };
            let (t, building) = if want_cues {
                // While the first pass reads the files, say how far it is: missing hits are not missing lines.
                let (have, _) = s.transcript_counts()?;
                let wanted = s.transcript_tracks_count()?;
                (Some(s.find_cues(&cue_filter, offset, size)?), (have < wanted).then_some((have, wanted)))
            } else {
                (None, None)
            };
            Ok((v, c, p, t, building))
        })
        .await?;
    if let Some((have, wanted)) = building {
        notes.push(format!(
            "the transcript index is still being built ({have} of {wanted} subtitle tracks read): some lines may be missing"
        ));
    }
    Ok(Json(SearchOut {
        scope,
        videos: videos.map(|v| page(v, paging)),
        channels: channels.map(|c| page(c, paging)),
        playlists: playlists.map(|p| page(p, paging)),
        transcripts: cues.map(|c| page(c, paging)),
        notes,
    }))
}

async fn channels(State(app): State<Arc<App>>, _: User, Q(p): Q<Paging>) -> Result<Json<Page<Channel>>, ApiError> {
    let paging = p.resolve();
    let (n, size) = paging;
    let rows = app.db(move |s| s.find_channels(&[], (n - 1) * size, size)).await?;
    Ok(Json(page(rows, paging)))
}

async fn channel(State(app): State<Arc<App>>, _: User, Path(id): Path<String>) -> Result<Json<Channel>, ApiError> {
    let id: ChannelId = id.parse().map_err(|_| ApiError::bad_request(format!("{id:?} is not a channel id")))?;
    app.db(move |s| s.channel(&id))
        .await?
        .map(|c| Json(Channel::from(c)))
        .ok_or_else(|| ApiError::not_found("no such channel in the library"))
}

#[derive(Serialize)]
struct QueueOut {
    id: YtVideoId,
    title: String,
    channel_name: String,
    /// `pending`, `priority`, `ignored`, `failed`.
    state: &'static str,
    /// Why it failed, or why it waits.
    message: Option<String>,
    keep: String,
    added_at: String,
    added_by: Option<String>,
    attempts: u32,
    /// Unix seconds: a pending item is held back until then.
    retry_at: Option<i64>,
    /// Only the audio will be downloaded.
    audio_only: bool,
    /// A kept video whose media file is downloaded again, at most this high.
    replace_height: Option<u32>,
    /// YouTube's picture, fetched once by the server (the browser never asks Google).
    cover_url: String,
}

impl From<QueueItem> for QueueOut {
    fn from(i: QueueItem) -> QueueOut {
        let message = match (&i.state, &i.waiting) {
            (QueueState::Failed { message }, _) => Some(message.clone()),
            (_, Some(w)) => Some(w.last_error.clone()),
            _ => None,
        };
        QueueOut {
            state: i.state.code(),
            message,
            keep: i.keep.to_code(),
            retry_at: i.waiting.as_ref().map(|w| w.until),
            cover_url: format!("/cover/{}", i.id),
            id: i.id,
            title: i.title,
            channel_name: i.channel_name,
            added_at: i.added_at,
            added_by: i.added_by,
            attempts: i.attempts,
            audio_only: i.audio_only,
            replace_height: i.replace_height,
        }
    }
}

async fn queue(State(app): State<Arc<App>>, _: User) -> Result<Json<Vec<QueueOut>>, ApiError> {
    let lib = Arc::clone(&app);
    let newest_first = tokio::task::spawn_blocking(move || lib.library.load_settings().map(|s| s.downloads.queue_newest_first))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
    Ok(Json(app.db(move |s| s.queue_list_in(newest_first)).await?.into_iter().map(QueueOut::from).collect()))
}

#[derive(Deserialize)]
struct AddIn {
    /// URLs or ids, as pasted.
    targets: Vec<String>,
    /// Also put the videos on the asking user's Watch later list; they show there once downloaded.
    #[serde(default)]
    later: bool,
    /// Old clients' choice: `watch-later…` now means `later`; everything is kept (archive).
    keep: Option<String>,
    /// Download before everything else.
    #[serde(default)]
    priority: bool,
    /// Only the audio (podcasts, music): smaller and faster, no picture.
    #[serde(default)]
    audio_only: bool,
    /// Start the runner (default true).
    run: Option<bool>,
}

#[derive(Serialize)]
struct Skipped {
    target: String,
    reason: String,
}

#[derive(Serialize)]
struct AddOut {
    queued: Vec<YtVideoId>,
    skipped: Vec<Skipped>,
    /// Why the runner was not started, when it was asked to.
    run_refused: Option<String>,
    /// Whether the videos went on the user's Watch later list.
    later: bool,
}

/// Any signed-in user may add; removing, retrying and deleting stay with administrators.
async fn queue_add(State(app): State<Arc<App>>, user: User, Json(b): Json<AddIn>) -> Result<Json<AddOut>, ApiError> {
    // tubekeep keeps every download: the old keep choice only says "Watch later".
    let later = b.later
        || matches!(b.keep.as_deref().map(str::parse::<Keep>).transpose().map_err(ApiError::bad_request)?, Some(Keep::WatchLater { .. }));
    let keep = Keep::Archive;
    if b.targets.is_empty() {
        return Err(ApiError::bad_request("targets is empty"));
    }
    let mut ids = Vec::new();
    let mut skipped = Vec::new();
    for t in &b.targets {
        match parse_target(t) {
            Ok(Target::Video(id)) => ids.push(id),
            Ok(_) => skipped.push(Skipped {
                target: t.clone(),
                reason: "a channel or playlist: subscribe to it (Subscriptions) to download its videos".into(),
            }),
            Err(e) => skipped.push(Skipped { target: t.clone(), reason: e.to_string() }),
        }
    }
    let (priority, audio_only) = (b.priority, b.audio_only);
    let (queued, mut in_library) = app
        .db(move |s| {
            let (mut queued, mut dup) = (Vec::new(), Vec::new());
            for id in ids {
                let now = now_rfc3339();
                let item = QueueItem { audio_only, ..QueueItem::pending(id.clone(), keep, priority, now.clone(), Some(user.name.clone())) };
                let added = s.queue_add(&item)?;
                if later && !matches!(added, Added::Ignored) {
                    s.later_ahead(&user.name, &id, &now)?;
                }
                match added {
                    Added::Queued => queued.push(id),
                    why => dup.push((id, why)),
                }
            }
            Ok((queued, dup))
        })
        .await?;
    skipped.extend(in_library.drain(..).map(|(id, why)| Skipped {
        target: id.to_string(),
        reason: match why {
            Added::Ignored => "deleted and ignored; retry it in the queue to download it again".into(),
            Added::AlreadyQueued => "already in the queue".into(),
            _ => "already in the library".into(),
        },
    }));
    // A name for each new item at once (TubeArchivist shows one too): YouTube's oEmbed, in the background, a
    // second apart; the probe at download time writes the full metadata over it anyway.
    if !queued.is_empty() {
        let (app2, ids) = (Arc::clone(&app), queued.clone());
        tokio::task::spawn_blocking(move || {
            for (i, id) in ids.iter().enumerate() {
                if i > 0 {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                if let Ok(Some((title, channel))) = app2.sources.oembed(id) {
                    let s = app2.connection();
                    if s.queue_get(id).ok().flatten().is_some_and(|q| q.title.is_empty()) {
                        let _ = s.queue_describe(id, &title, &channel);
                    }
                }
            }
        });
    }
    let run_refused = if b.run.unwrap_or(true) && !queued.is_empty() { app.worker.submit(Task::Download).err() } else { None };
    Ok(Json(AddOut { queued, skipped, run_refused, later }))
}

async fn queue_remove(State(app): State<Arc<App>>, _: Admin, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let id = parse_youtube(&id)?;
    app.db(move |s| {
        s.queue_remove(&id)?;
        s.later_forget_absent(&id)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ClearQuery {
    state: String,
}

#[derive(Serialize)]
struct ClearOut {
    removed: usize,
}

/// Empties one state of the queue (the Downloads page's "Remove all" for the shown filter).
async fn queue_clear(State(app): State<Arc<App>>, _: Admin, Q(q): Q<ClearQuery>) -> Result<Json<ClearOut>, ApiError> {
    if !["pending", "priority", "failed", "ignored"].contains(&q.state.as_str()) {
        return Err(ApiError::bad_request("state is pending, priority, failed or ignored"));
    }
    let removed = app.db(move |s| s.queue_clear(&q.state)).await?;
    Ok(Json(ClearOut { removed }))
}

/// Never download this one (a later scan does not queue it again).
async fn queue_ignore(State(app): State<Arc<App>>, _: Admin, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let id = parse_youtube(&id)?;
    let found = app
        .db(move |s| {
            if s.queue_get(&id)?.is_none() {
                return Ok(false);
            }
            s.queue_set_state(&id, &QueueState::Ignored)?;
            Ok(true)
        })
        .await?;
    if found { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found("not in the queue")) }
}

/// A failed or ignored item goes back to pending, its attempts reset.
async fn queue_retry(State(app): State<Arc<App>>, _: Admin, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let id = parse_youtube(&id)?;
    let found = app
        .db(move |s| {
            if s.queue_get(&id)?.is_none() {
                return Ok(false);
            }
            s.queue_set_state(&id, &QueueState::Pending { priority: false })?;
            Ok(true)
        })
        .await?;
    if found { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found("not in the queue")) }
}

#[derive(Serialize)]
struct NowOut {
    /// Why the runner did not start (YouTube's throttle still holds it back), if it did not.
    run_refused: Option<String>,
}

/// Downloads this one item now: first in the queue (priority), any wait and attempt count cleared (a failed or
/// ignored one too), and the runner started. A run already going takes it next.
async fn queue_now(State(app): State<Arc<App>>, _: Admin, Path(id): Path<String>) -> Result<Json<NowOut>, ApiError> {
    let id = parse_youtube(&id)?;
    let found = app
        .db(move |s| {
            if s.queue_get(&id)?.is_none() {
                return Ok(false);
            }
            s.queue_set_state(&id, &QueueState::Pending { priority: true })?;
            Ok(true)
        })
        .await?;
    if !found {
        return Err(ApiError::not_found("not in the queue"));
    }
    Ok(Json(NowOut { run_refused: app.worker.submit(Task::Download).err() }))
}

async fn tasks(State(app): State<Arc<App>>, _: User) -> Json<Status> {
    Json(app.worker.status())
}

/// What went wrong outside a page request since the server started, newest first (admins: it names files and
/// accounts).
/// What runs in the background besides the runner: the transcript index, the small pictures, the file updates.
async fn background(_: User) -> Json<Vec<crate::background::Job>> {
    Json(crate::background::list())
}

async fn problems(_: Admin) -> Json<Vec<tubekeep_core::problems::Problem>> {
    Json(tubekeep_core::problems::list())
}

fn submit(app: &App, t: Task) -> Result<StatusCode, ApiError> {
    app.worker.submit(t).map(|()| StatusCode::ACCEPTED).map_err(ApiError::conflict)
}

async fn task_download(State(app): State<Arc<App>>, _: Admin) -> Result<StatusCode, ApiError> {
    submit(&app, Task::Download)
}

#[derive(Deserialize, Default)]
struct RefreshIn {
    /// Empty or missing: what the schedule says is due.
    #[serde(default)]
    ids: Vec<String>,
}

async fn task_refresh(State(app): State<Arc<App>>, _: Admin, body: Option<Json<RefreshIn>>) -> Result<StatusCode, ApiError> {
    let ids = body.map(|Json(b)| b.ids).unwrap_or_default().iter().map(|s| parse_youtube(s)).collect::<Result<Vec<_>, _>>()?;
    submit(&app, Task::Refresh(ids))
}

async fn task_stop(State(app): State<Arc<App>>, _: Admin) -> StatusCode {
    app.worker.stop();
    StatusCode::ACCEPTED
}

/// Ends YouTube's hold-off at once: the next run asks YouTube again (and a new refusal starts a new hold-off).
async fn task_holdoff_lift(State(app): State<Arc<App>>, _: Admin) -> Result<Json<serde_json::Value>, ApiError> {
    let lifted = lift_holdoff(&app).await?;
    Ok(Json(serde_json::json!({ "lifted": lifted })))
}

/// Lifts the hold-off in the runner and in the index.
pub(crate) async fn lift_holdoff(app: &Arc<App>) -> Result<bool, ApiError> {
    let lifted = app.worker.lift_holdoff();
    app.db(|s| s.meta_set(crate::worker::HOLDOFF_KEY, "0")).await?;
    Ok(lifted)
}

/// Server-sent events: first `status` (the snapshot), then every runner event as `job`, its JSON tagged by
/// `event` (`item_started`, `progress`, …). A client that falls behind gets `lagged` and should re-read
/// `/tasks`.
async fn events(State(app): State<Arc<App>>, _: User) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let first = SseEvent::default().event("status").json_data(app.worker.status()).unwrap_or_default();
    let rest = BroadcastStream::new(app.worker.subscribe()).map(|r| {
        Ok(match r {
            Ok(e) => SseEvent::default().event("job").json_data(&e).unwrap_or_default(),
            Err(_) => SseEvent::default().event("lagged").data("{}"),
        })
    });
    Sse::new(tokio_stream::once(Ok(first)).chain(rest)).keep_alive(KeepAlive::default())
}

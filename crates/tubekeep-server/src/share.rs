//! The public pages under `/s/` (docs/SHARING.md): read-only, no sign-in, served without the web app. Plain HTML
//! from the server and the browser's own `<video>`; no script runs, and the Content-Security-Policy forbids any.
//! Nothing here reads a session, a token or `Remote-User`: what is shown is decided by the settings
//! ([`tubekeep_core::sharing`]) and, for a share link, by the link alone. Everything that is not allowed answers the
//! same "not found" as what does not exist, so the pages cannot be used to learn what the library holds.

use crate::{App, media, watch};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Router, middleware};
use std::fmt::Write as _;
use std::sync::Arc;
use tubekeep_core::VideoId;
use tubekeep_core::sharing::{ShareTarget, SharingSettings, Targets};
use tubekeep_store::{ShareLink, VideoDetail, VideoRow};

/// Cards per page of a listing.
const PAGE: u32 = 48;
/// Comments shown on a video's page (the first ones, as yt-dlp ordered them: top comments first).
const COMMENTS: usize = 300;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/s", get(catalogue))
        .route("/s/", get(catalogue))
        .route("/s/style.css", get(stylesheet))
        .route("/s/v/{id}", get(public_video))
        .route("/s/v/{id}/{asset}", get(public_asset))
        .route("/s/v/{id}/subs/{file}", get(public_subtitle))
        .route("/s/l/{token}", get(link_landing))
        .route("/s/l/{token}/v/{id}", get(link_video))
        .route("/s/l/{token}/v/{id}/{asset}", get(link_asset))
        .route("/s/l/{token}/v/{id}/subs/{file}", get(link_subtitle))
        // The web app's watch page, read-only (`web/src/Shared.svelte`): its files, and the JSON it reads.
        .route("/s/app/{*file}", get(app_file))
        .route("/s/api/videos/{id}", get(public_api_video))
        .route("/s/api/videos/{id}/{what}", get(public_api_extra))
        .route("/s/l/{token}/api/target", get(link_api_target))
        .route("/s/l/{token}/api/videos/{id}", get(link_api_video))
        .route("/s/l/{token}/api/videos/{id}/{what}", get(link_api_extra))
        // Anything else under /s/ is this page's "not found", never the web app (whose files live outside /s/).
        .route("/s/{*rest}", get(|| async { not_found() }))
        .layer(middleware::map_response(harden))
}

/// Headers on every public answer: no script (but the web app's own, on its page), no framing, no referrer, not indexed.
async fn harden(mut r: Response) -> Response {
    let h = r.headers_mut();
    let set = |h: &mut axum::http::HeaderMap, k: &'static str, v: &'static str| {
        h.insert(k, HeaderValue::from_static(v));
    };
    if !h.contains_key("content-security-policy") {
        set(
            h,
            "content-security-policy",
            "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        );
    }
    set(h, "x-content-type-options", "nosniff");
    set(h, "referrer-policy", "no-referrer");
    set(h, "x-frame-options", "DENY");
    set(h, "x-robots-tag", "noindex, nofollow");
    set(h, "cross-origin-resource-policy", "same-origin");
    r
}

/// The one answer for "not allowed", "no such thing" and "something broke" alike.
fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Html(page("Not found", "<p class=\"sub\">There is nothing here.</p>"))).into_response()
}

/// How the visitor came: by the public rules, or by a share link.
struct Visit {
    settings: SharingSettings,
    link: Option<(ShareLink, ShareTarget)>,
}

impl Visit {
    /// Where this visit's pages live: `/s` or `/s/l/<token>`.
    fn base(&self) -> String {
        match &self.link {
            Some((l, _)) => format!("/s/l/{}", l.token),
            None => "/s".into(),
        }
    }

    fn grant(&self) -> Option<&ShareTarget> {
        self.link.as_ref().map(|(_, t)| t)
    }
}

/// A token as [`new_token`] makes them: 32 lower-case hex digits. Anything else never reaches the index.
fn token_shape(t: &str) -> bool {
    t.len() == 32 && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A fresh link token: 128 random bits.
pub fn new_token() -> String {
    crate::login::new_token().0[..32].to_owned()
}

/// The visit, or `None` (sharing off, an unknown or expired link).
async fn visit(app: &Arc<App>, token: Option<String>) -> Option<Visit> {
    let settings = app.library.load_settings().ok()?.sharing;
    if !settings.enabled {
        return None;
    }
    let link = match token {
        None => None,
        Some(t) if token_shape(&t) => {
            let l = app.db(move |s| s.share_get(&t, tubekeep_jobs::unix_now())).await.ok()??;
            let target = l.target()?;
            Some((l, target))
        }
        Some(_) => return None,
    };
    Some(Visit { settings, link })
}

/// The video, when this visit may see it.
async fn allowed(app: &Arc<App>, v: &Visit, id: &str) -> Option<VideoDetail> {
    let id: VideoId = id.parse().ok()?;
    let (d, lists) = app
        .db(move |s| {
            let Some(d) = s.video(&id)? else { return Ok(None) };
            let lists = s.playlists_holding(&id)?;
            Ok(Some((d, lists)))
        })
        .await
        .ok()??;
    let ok = d.row.media.is_some() && v.settings.allows(&d.row.id, &d.row.channel_id, &lists, v.grant());
    ok.then_some(d)
}

#[derive(serde::Deserialize)]
struct PageQuery {
    p: Option<u32>,
}

async fn catalogue(State(app): State<Arc<App>>, Query(q): Query<PageQuery>) -> Response {
    let Some(v) = visit(&app, None).await.filter(|v| v.settings.catalogue) else { return not_found() };
    let title = if v.settings.title.trim().is_empty() { "Shared videos".to_owned() } else { v.settings.title.clone() };
    listing(&app, &v, Targets::of(&v.settings.allow), &title, q.p.unwrap_or(1)).await
}

async fn link_landing(State(app): State<Arc<App>>, Path(token): Path<String>, Query(q): Query<PageQuery>) -> Response {
    let Some(v) = visit(&app, Some(token)).await else { return not_found() };
    let (link, target) = v.link.clone().expect("a link visit");
    let t = link.token.clone();
    let _ = app.db(move |s| s.share_seen(&t)).await;
    match &target {
        ShareTarget::Video(id) => video_page(&app, &v, id.as_str()).await,
        ShareTarget::Channel(_) | ShareTarget::Playlist(_) => {
            let mut only = Targets::default();
            only.add(&target);
            listing(&app, &v, only, &link.label, q.p.unwrap_or(1)).await
        }
    }
}

/// A page of the videos `allow` names (and the deny list does not), as cards.
async fn listing(app: &Arc<App>, v: &Visit, allow: Targets, title: &str, page_no: u32) -> Response {
    let deny = Targets::of(&v.settings.deny);
    let page_no = page_no.clamp(1, 10_000);
    let Ok((rows, total)) = app.db(move |s| s.shared_videos(&allow, &deny, (page_no - 1) * PAGE, PAGE)).await else {
        return not_found();
    };
    let base = v.base();
    let mut body = format!("<h1>{}</h1><p class=\"sub\">{} videos</p><ul class=\"grid\">", esc(title), total);
    for r in &rows {
        card(&mut body, &base, r);
    }
    body.push_str("</ul>");
    let pages = total.div_ceil(u64::from(PAGE));
    if pages > 1 {
        let link = if v.link.is_some() { base.clone() } else { "/s/".into() };
        body.push_str("<nav class=\"pages\">");
        if page_no > 1 {
            let _ = write!(body, "<a href=\"{link}?p={}\">← Newer</a>", page_no - 1);
        }
        let _ = write!(body, "<span>Page {page_no} of {pages}</span>");
        if u64::from(page_no) < pages {
            let _ = write!(body, "<a href=\"{link}?p={}\">Older →</a>", page_no + 1);
        }
        body.push_str("</nav>");
    }
    Html(page(title, &body)).into_response()
}

fn card(out: &mut String, base: &str, r: &VideoRow) {
    let id = r.id.as_str();
    let _ = write!(
        out,
        "<li><a href=\"{base}/v/{id}\"><img src=\"{base}/v/{id}/thumb\" alt=\"\" loading=\"lazy\" width=\"320\" height=\"180\"><span class=\"t\">{}</span></a><span class=\"sub\">{}{}</span></li>",
        esc(&r.title),
        esc(&r.channel_name),
        r.duration_s.map(|d| format!(" · {}", duration(d))).unwrap_or_default()
    );
}

async fn public_video(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let Some(v) = visit(&app, None).await else { return not_found() };
    video_page(&app, &v, &id).await
}

async fn link_video(State(app): State<Arc<App>>, Path((token, id)): Path<(String, String)>) -> Response {
    let Some(v) = visit(&app, Some(token)).await else { return not_found() };
    video_page(&app, &v, &id).await
}

/// The web app's page for a shared video: its files from `/s/app/` (only `/s/` is open past a sign-in proxy), no
/// manifest (it needs the session). The CSP lets the app's own script run and nothing else.
fn app_page() -> Option<Response> {
    let html = std::str::from_utf8(crate::web::asset("/index.html")?).ok()?;
    let html: String = html
        .lines()
        .filter(|l| !l.contains("rel=\"manifest\""))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\"/assets/", "\"/s/app/assets/")
        .replace("\"/favicon.png\"", "\"/s/app/favicon.png\"")
        .replace("\"/apple-touch-icon.png\"", "\"/s/app/apple-touch-icon.png\"");
    let mut r = Html(html).into_response();
    let h = r.headers_mut();
    h.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    );
    h.insert("cache-control", HeaderValue::from_static("no-cache"));
    Some(r)
}

/// `/s/app/…`: the web app's built files (scripts, styles, icons), nothing else of the server.
async fn app_file(Path(file): Path<String>) -> Response {
    let path = format!("/{file}");
    let ok = file.starts_with("assets/") || (file.ends_with(".png") && !file.contains('/'));
    match crate::web::asset(&path).filter(|_| ok) {
        Some(bytes) => {
            let cache = if file.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
            ([("content-type", crate::web::content_type(&path)), ("cache-control", cache)], bytes).into_response()
        }
        None => not_found(),
    }
}

async fn public_api_video(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let Some(v) = visit(&app, None).await else { return not_found() };
    api_video(&app, &v, &id).await
}

async fn link_api_video(State(app): State<Arc<App>>, Path((token, id)): Path<(String, String)>) -> Response {
    let Some(v) = visit(&app, Some(token)).await else { return not_found() };
    api_video(&app, &v, &id).await
}

/// Which video a link to one video shows (its landing page names none in the path).
async fn link_api_target(State(app): State<Arc<App>>, Path(token): Path<String>) -> Response {
    match visit(&app, Some(token)).await.and_then(|v| v.link).map(|(_, t)| t) {
        Some(ShareTarget::Video(id)) => axum::Json(serde_json::json!({ "video": id.as_str() })).into_response(),
        _ => not_found(),
    }
}

async fn public_api_extra(State(app): State<Arc<App>>, Path((id, what)): Path<(String, String)>) -> Response {
    let Some(v) = visit(&app, None).await else { return not_found() };
    api_extra(&app, &v, &id, &what).await
}

async fn link_api_extra(State(app): State<Arc<App>>, Path((token, id, what)): Path<(String, String, String)>) -> Response {
    let Some(v) = visit(&app, Some(token)).await else { return not_found() };
    api_extra(&app, &v, &id, &what).await
}

/// The video as `/api/v1/videos/<id>` gives it, for nobody (no progress, lists or history), its files under this
/// visit's paths, and only what the sharing settings show.
async fn api_video(app: &Arc<App>, v: &Visit, id: &str) -> Response {
    let Some(d) = allowed(app, v, id).await else { return not_found() };
    let Ok(Some(mut f)) = crate::api::full(app, d.row.id.clone(), None).await else { return not_found() };
    let s = &v.settings;
    let base = format!("{}/v/{}", v.base(), d.row.id);
    f.card.media_url = Some(format!("{base}/media"));
    f.card.thumb_url = format!("{base}/thumb");
    if s.show_subtitles {
        for t in &mut f.subtitles {
            t.url = format!("{base}/subs/{}{}.vtt", t.lang, if t.auto { ".auto" } else { "" });
        }
    } else {
        f.subtitles.clear();
    }
    if !s.show_description {
        f.description.clear();
    }
    if !s.show_comments {
        f.has_comments = false;
        f.has_live_chat = false;
    }
    axum::Json(f).into_response()
}

/// The timeline (always), the comments and the live chat (when the settings show comments).
async fn api_extra(app: &Arc<App>, v: &Visit, id: &str, what: &str) -> Response {
    let Some(d) = allowed(app, v, id).await else { return not_found() };
    let suffix = match what {
        "timeline" => ".info.json.zst",
        "comments" if v.settings.show_comments => ".comments.json.zst",
        "live_chat" if v.settings.show_comments => ".live_chat.json.zst",
        _ => return not_found(),
    };
    let Ok(path) = watch::sidecar(app, d.row.id.as_str(), suffix.into()).await else { return not_found() };
    let Ok(bytes) = watch::read(path).await else { return not_found() };
    let json = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).unwrap_or(serde_json::Value::Null);
    use tubekeep_files::player;
    match what {
        "timeline" => axum::Json(bytes.map(|b| player::timeline(&json(&b))).unwrap_or_default()).into_response(),
        "comments" => axum::Json(bytes.map(|b| player::comments(&json(&b))).unwrap_or_default()).into_response(),
        _ => axum::Json(bytes.map(|b| player::live_chat(&String::from_utf8_lossy(&b))).unwrap_or_default()).into_response(),
    }
}

async fn video_page(app: &Arc<App>, v: &Visit, id: &str) -> Response {
    let Some(d) = allowed(app, v, id).await else { return not_found() };
    if let Some(page) = app_page() {
        return page;
    }
    let base = format!("{}/v/{}", v.base(), d.row.id);
    let s = &v.settings;
    let mut body = String::new();
    let _ = write!(body, "<video controls preload=\"metadata\" poster=\"{base}/thumb\" src=\"{base}/media\">");
    if s.show_subtitles {
        for (i, (lang, auto)) in d.subtitles.iter().enumerate() {
            let label = format!("{lang}{}", if *auto { ".auto" } else { "" });
            let name = format!("{lang}{}", if *auto { " (automatic)" } else { "" });
            let _ = write!(
                body,
                "<track kind=\"subtitles\" src=\"{base}/subs/{}.vtt\" srclang=\"{}\" label=\"{}\"{}>",
                esc(&label),
                esc(lang),
                esc(&name),
                if i == 0 && !auto { " default" } else { "" }
            );
        }
    }
    body.push_str("Your browser cannot play this video here.</video>");
    let _ = write!(
        body,
        "<h1>{}</h1><p class=\"sub\">{}{}{}</p>",
        esc(&d.row.title),
        esc(&d.row.channel_name),
        d.row.upload_date.as_deref().map(|u| format!(" · {}", esc(u))).unwrap_or_default(),
        d.row.duration_s.map(|x| format!(" · {}", duration(x))).unwrap_or_default()
    );
    if s.show_description && !d.description.trim().is_empty() {
        let _ = write!(body, "<div class=\"desc\">{}</div>", esc(&d.description));
    }
    if s.show_comments && d.has_comments {
        comments(app, &d, &mut body).await;
    }
    let back = if v.link.as_ref().is_some_and(|(_, t)| !matches!(t, ShareTarget::Video(_))) {
        Some(v.base())
    } else if v.link.is_none() && s.catalogue {
        Some("/s/".into())
    } else {
        None
    };
    if let Some(b) = back {
        let _ = write!(body, "<p><a href=\"{b}\">← All shared videos</a></p>");
    }
    Html(page(&d.row.title, &body)).into_response()
}

async fn comments(app: &Arc<App>, d: &VideoDetail, out: &mut String) {
    let Ok(path) = watch::sidecar(app, d.row.id.as_str(), ".comments.json.zst".into()).await else { return };
    let Ok(Some(bytes)) = watch::read(path).await else { return };
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return };
    let all = tubekeep_files::player::comments(&json);
    let _ = write!(out, "<h2>Comments</h2><ul class=\"comments\">");
    for c in all.iter().take(COMMENTS) {
        let _ = write!(
            out,
            "<li{}><b>{}</b>{}<div>{}</div></li>",
            if c.parent.is_some() { " class=\"reply\"" } else { "" },
            esc(&c.author),
            if c.likes > 0 { format!(" <span class=\"sub\">· {} likes</span>", c.likes) } else { String::new() },
            esc(&c.text)
        );
    }
    out.push_str("</ul>");
    if all.len() > COMMENTS {
        let _ = write!(out, "<p class=\"sub\">… and {} more.</p>", all.len() - COMMENTS);
    }
}

async fn public_asset(State(app): State<Arc<App>>, Path((id, asset)): Path<(String, String)>, req: Request) -> Response {
    let Some(v) = visit(&app, None).await else { return not_found() };
    asset_of(&app, &v, &id, &asset, req).await
}

async fn link_asset(State(app): State<Arc<App>>, Path((token, id, asset)): Path<(String, String, String)>, req: Request) -> Response {
    let Some(v) = visit(&app, Some(token)).await else { return not_found() };
    asset_of(&app, &v, &id, &asset, req).await
}

/// The video's file (byte ranges, so the player can seek) or its thumbnail (a card-sized copy).
async fn asset_of(app: &Arc<App>, v: &Visit, id: &str, asset: &str, req: Request) -> Response {
    let Some(d) = allowed(app, v, id).await else { return not_found() };
    let path = match asset {
        "media" => d.row.media.as_deref().and_then(|rel| media::inside(app, rel).ok()),
        "thumb" => media::thumb_file(app, d.row.id.clone(), Some(640)).await.ok(),
        _ => None,
    };
    match path {
        Some(p) => media::send(p, req).await.unwrap_or_else(|_| not_found()),
        None => not_found(),
    }
}

async fn public_subtitle(State(app): State<Arc<App>>, Path((id, file)): Path<(String, String)>, req: Request) -> Response {
    let Some(v) = visit(&app, None).await else { return not_found() };
    subtitle_of(&app, &v, &id, &file, req).await
}

async fn link_subtitle(State(app): State<Arc<App>>, Path((token, id, file)): Path<(String, String, String)>, req: Request) -> Response {
    let Some(v) = visit(&app, Some(token)).await else { return not_found() };
    subtitle_of(&app, &v, &id, &file, req).await
}

/// One of the video's subtitle tracks, when the settings show subtitles and the video has that track.
async fn subtitle_of(app: &Arc<App>, v: &Visit, id: &str, file: &str, req: Request) -> Response {
    let Some(label) = watch::subtitle_label(file).map(str::to_owned) else { return not_found() };
    let Some(d) = allowed(app, v, id).await.filter(|_| v.settings.show_subtitles) else { return not_found() };
    let has = d.subtitles.iter().any(|(lang, auto)| format!("{lang}{}", if *auto { ".auto" } else { "" }) == label);
    let rel = format!("{}/{}.{label}.vtt", d.channel_dir, d.stem);
    match media::inside(app, &rel) {
        Ok(p) if has => media::send(p, req).await.unwrap_or_else(|_| not_found()),
        _ => not_found(),
    }
}

/// The administrators' side, under `/api/v1`: the share links (Settings → Sharing, and the Share buttons).
pub fn api_routes() -> Router<Arc<App>> {
    use axum::routing::delete;
    Router::new().route("/shares", get(links_list).post(link_create)).route("/shares/{token}", delete(link_remove))
}

#[derive(serde::Deserialize)]
struct LinkIn {
    /// A video, channel or playlist id (or a YouTube link to one).
    target: String,
    /// Days until the link stops working; none: until it is removed.
    expires_days: Option<u32>,
}

#[derive(serde::Serialize)]
struct LinkOut {
    #[serde(flatten)]
    link: ShareLink,
    /// The page's path (`/s/l/<token>`); the browser puts its own origin in front.
    path: String,
    /// Whether the link shows anything now: sharing is on and the deny list does not hide its target.
    working: bool,
}

fn link_out(link: ShareLink, s: &SharingSettings) -> LinkOut {
    let hidden = link.target().is_some_and(|t| {
        let deny = Targets::of(&s.deny);
        match &t {
            ShareTarget::Video(v) => deny.videos.iter().any(|x| x == v.as_str()),
            ShareTarget::Channel(c) => deny.channels.iter().any(|x| x == c.as_str()),
            ShareTarget::Playlist(p) => deny.playlists.contains(p),
        }
    });
    LinkOut { path: format!("/s/l/{}", link.token), working: s.enabled && !hidden, link }
}

async fn links_list(State(app): State<Arc<App>>, _: crate::auth::Admin) -> Result<axum::Json<Vec<LinkOut>>, crate::ApiError> {
    // The settings file is on the library's disk: read off the async threads (a busy disk held up every request).
    let lib = Arc::clone(&app);
    let s = tokio::task::spawn_blocking(move || lib.library.load_settings())
        .await
        .map_err(|e| crate::ApiError::internal(format!("settings task: {e}")))?
        .map_err(|e| crate::ApiError::internal(e.to_string()))?
        .sharing;
    let links = app.db(|st| st.share_links()).await?;
    Ok(axum::Json(links.into_iter().map(|l| link_out(l, &s)).collect()))
}

async fn link_create(
    State(app): State<Arc<App>>,
    admin: crate::auth::Admin,
    axum::Json(b): axum::Json<LinkIn>,
) -> Result<(StatusCode, axum::Json<LinkOut>), crate::ApiError> {
    let target = ShareTarget::parse(&b.target)
        .ok_or_else(|| crate::ApiError::bad_request(format!("{:?} is not a video, channel or playlist", b.target)))?;
    let t = target.clone();
    let label = app
        .db(move |s| {
            Ok(match &t {
                ShareTarget::Video(v) => s.video(v)?.map(|d| d.row.title),
                ShareTarget::Channel(c) => s.channel(c)?.map(|c| c.name),
                ShareTarget::Playlist(p) => s.playlist_title_any(p)?,
            })
        })
        .await?
        .ok_or_else(|| crate::ApiError::not_found("no such video, channel or playlist in the library"))?;
    let now = tubekeep_jobs::unix_now();
    let link = ShareLink {
        token: new_token(),
        kind: target.kind().into(),
        target: target.code(),
        label,
        created_by: admin.0.name.clone(),
        created_at: now,
        expires_at: b.expires_days.filter(|d| *d > 0).map(|d| now + i64::from(d.min(3650)) * 86_400),
        views: 0,
    };
    let saved = link.clone();
    app.db(move |s| s.share_add(&saved)).await?;
    let s = app.library.load_settings().map_err(|e| crate::ApiError::internal(e.to_string()))?.sharing;
    Ok((StatusCode::CREATED, axum::Json(link_out(link, &s))))
}

async fn link_remove(State(app): State<Arc<App>>, _: crate::auth::Admin, Path(token): Path<String>) -> Result<StatusCode, crate::ApiError> {
    if app.db(move |s| s.share_remove(&token)).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(crate::ApiError::not_found("no such link"))
    }
}

/// Text for HTML: the five characters that could open markup or an attribute, escaped.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn duration(s: u64) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The whole page: `body` is already escaped HTML.
fn page(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<meta name=\"robots\" content=\"noindex, nofollow\"><meta name=\"referrer\" content=\"no-referrer\"><title>{}</title><link rel=\"stylesheet\" href=\"/s/style.css\"></head>\
<body><main>{body}</main></body></html>",
        esc(title)
    )
}

/// The pages' one stylesheet, from `/s/` like everything else they load (no inline style: the CSP allows none).
/// Available while sharing is off too: it says nothing about the library.
async fn stylesheet() -> Response {
    ([("content-type", "text/css; charset=utf-8"), ("cache-control", "public, max-age=3600")], STYLE).into_response()
}

/// The app's look in a few lines, light or dark as the reader's system is (no web font, no script).
const STYLE: &str = "\
:root{color-scheme:light dark;--wall:light-dark(#27307a,#0a0c15);--panel:light-dark(#fbfbfd,#151824);--ink:light-dark(#14172a,#f1f3fb);\
--soft:light-dark(#575a69,#acafba);--card:light-dark(#f0f1f5,#1e212d);--line:light-dark(#dddee4,#323541);--accent:light-dark(#3f58cf,#94abff)}\
*{box-sizing:border-box}body{margin:0;padding:10px;background:var(--wall);color:var(--ink);font:15px/1.45 system-ui,sans-serif}\
main{max-width:78rem;min-height:calc(100vh - 20px);margin:0 auto;padding:24px 28px;border-radius:20px;background:var(--panel)}\
a{color:var(--accent);text-decoration:none}a:hover{text-decoration:underline}:focus-visible{outline:2px solid var(--accent);outline-offset:2px}\
h1{font-size:1.7rem;line-height:1.15;letter-spacing:-.02em;margin:16px 0 6px;overflow-wrap:anywhere}h2{font-size:1.15rem;margin:26px 0 10px}.sub{color:var(--soft);font-size:13.5px}\
video{width:100%;max-height:75vh;background:#000;border-radius:12px;display:block}\
.desc{white-space:pre-wrap;background:var(--card);border-radius:14px;padding:14px 16px;margin-top:14px;overflow-wrap:anywhere}\
.grid{list-style:none;padding:0;margin:16px 0;display:grid;grid-template-columns:repeat(auto-fill,minmax(15rem,1fr));gap:24px 16px}\
.grid a{color:inherit}.grid img{width:100%;height:auto;aspect-ratio:16/9;object-fit:cover;border-radius:9px;background:var(--card);display:block}\
.grid .t{display:block;margin-top:9px;font-weight:700;line-height:1.3;overflow-wrap:anywhere}\
.comments{list-style:none;padding:0;max-width:56rem}.comments li{margin:0 0 16px}.comments li.reply{margin-left:32px}\
.comments div{white-space:pre-wrap;overflow-wrap:anywhere}.pages{display:flex;gap:16px;align-items:center;margin:20px 0}\
@media(max-width:600px){body{padding:0}main{min-height:100vh;border-radius:0;padding:16px}}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_in_titles_and_comments_stays_text() {
        assert_eq!(esc(r#"<script>alert("x")</script> & 'y'"#), "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &#39;y&#39;");
    }

    #[test]
    fn only_tokens_of_the_right_shape_reach_the_index() {
        let t = new_token();
        assert!(token_shape(&t), "{t}");
        assert_ne!(new_token(), t);
        for bad in ["", "abc", &"g".repeat(32), &"A".repeat(32), "../../../../etc/passwd0000000000"] {
            assert!(!token_shape(bad), "{bad}");
        }
    }
}

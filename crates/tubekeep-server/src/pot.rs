//! The PO-token broker: yt-dlp asks, a browser answers (docs/YOUTUBE.md "PO tokens from your browser").
//!
//! YouTube binds most PO tokens to one session or one video, so a token cannot be copied once from a browser
//! and reused: each must be minted when yt-dlp needs it. The browser extension can do that with YouTube's own
//! code on a youtube.com page (its `WebPoClient`, as yt-dlp-getpot-wpc does with a browser of its own). So:
//!
//! - yt-dlp's plugin (`docker/yt-dlp-plugins`) posts `POST /pot/mint` with the content binding and a key made
//!   at start (it runs on this machine; the key keeps anyone else from using a browser through us);
//! - an administrator's extension waits on `GET /api/v1/pot/next` (a long poll, ~25 s); a job is handed to the
//!   first one waiting, which mints and answers `POST /api/v1/pot/{id}`;
//! - no browser seen in the last [`POT_BROWSER_FRESH_SECS`]: `/pot/mint` answers 503 at once and yt-dlp
//!   carries on without a token, exactly as before.

use crate::{ApiError, App, auth::Admin};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};
use tubekeep_ytdlp::{POT_BROWSER_FRESH_SECS, PotBroker};

/// How long yt-dlp waits for a browser's token, and how long a browser's poll waits for work.
const MINT_WAIT: Duration = Duration::from_secs(45);
const POLL_WAIT: Duration = Duration::from_secs(25);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    /// What the token is bound to: a visitor's data, an account's session id, or a video id.
    pub content_binding: String,
    #[serde(default)]
    pub binding_type: Option<String>,
    /// `gvs`, `player` or `subs`.
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub client: Option<String>,
    #[serde(default)]
    pub video_id: Option<String>,
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    jobs: VecDeque<Job>,
    answers: HashMap<u64, oneshot::Sender<Result<String, String>>>,
    browser_user: Option<String>,
    minted: u64,
    last_minted_at: Option<i64>,
    last_error: Option<(i64, String)>,
}

pub struct Broker {
    /// The address and key yt-dlp's plugin uses, and when a browser was last seen (shared with yt-dlp's side).
    pub link: PotBroker,
    inner: Mutex<Inner>,
    work: Notify,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

impl Broker {
    pub fn new(link: PotBroker) -> Broker {
        Broker { link, inner: Mutex::default(), work: Notify::new() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail(&self, message: &str) {
        tubekeep_core::problems::report("pot", message, vec![]);
        self.lock().last_error = Some((now(), message.to_owned()));
    }

    /// yt-dlp's request: queued for a browser, answered when it mints (or the wait ends).
    async fn mint(&self, mut job: Job) -> Result<String, (StatusCode, String)> {
        if !self.link.browser_ready() {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "no browser with the tubekeep extension is standing by".into()));
        }
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut g = self.lock();
            g.next_id += 1;
            job.id = g.next_id;
            g.answers.insert(job.id, tx);
            g.jobs.push_back(job.clone());
            job.id
        };
        self.work.notify_one();
        let answer = tokio::time::timeout(MINT_WAIT, rx).await;
        let mut g = self.lock();
        g.jobs.retain(|j| j.id != id);
        g.answers.remove(&id);
        match answer {
            Ok(Ok(Ok(token))) => {
                g.minted += 1;
                g.last_minted_at = Some(now());
                Ok(token)
            }
            Ok(Ok(Err(e))) => {
                drop(g);
                self.fail(&format!("the browser could not make a token: {e}"));
                Err((StatusCode::BAD_GATEWAY, e))
            }
            Ok(Err(_)) | Err(_) => {
                drop(g);
                let m = format!("no browser answered within {} s", MINT_WAIT.as_secs());
                self.fail(&m);
                Err((StatusCode::GATEWAY_TIMEOUT, m))
            }
        }
    }

    /// A browser's poll: the next job, waiting up to `POLL_WAIT` for one.
    async fn next(&self, user: &str) -> Option<Job> {
        let deadline = tokio::time::Instant::now() + POLL_WAIT;
        loop {
            self.link.browser_seen.store(now(), Ordering::Relaxed);
            {
                let mut g = self.lock();
                g.browser_user = Some(user.to_owned());
                if let Some(j) = g.jobs.pop_front() {
                    return Some(j);
                }
            }
            if tokio::time::timeout_at(deadline, self.work.notified()).await.is_err() {
                // Still here at the end of the wait: seen until now.
                self.link.browser_seen.store(now(), Ordering::Relaxed);
                return None;
            }
        }
    }

    fn answer(&self, id: u64, result: Result<String, String>) -> bool {
        match self.lock().answers.remove(&id) {
            Some(tx) => tx.send(result).is_ok(),
            None => false,
        }
    }

    pub fn status(&self) -> PotStatus {
        let seen = self.link.browser_seen.load(Ordering::Relaxed);
        let g = self.lock();
        PotStatus {
            browser_ready: self.link.browser_ready(),
            browser_seen_at: (seen > 0).then_some(seen),
            browser_user: g.browser_user.clone(),
            minted: g.minted,
            last_minted_at: g.last_minted_at,
            last_error: g.last_error.as_ref().map(|(at, m)| LastError { at: *at, message: m.clone() }),
            fresh_seconds: POT_BROWSER_FRESH_SECS,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LastError {
    pub at: i64,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct PotStatus {
    /// A browser asked for work within `fresh_seconds`: yt-dlp adds the `mweb` client and asks for tokens.
    pub browser_ready: bool,
    pub browser_seen_at: Option<i64>,
    pub browser_user: Option<String>,
    /// Tokens minted since the server started.
    pub minted: u64,
    pub last_minted_at: Option<i64>,
    pub last_error: Option<LastError>,
    pub fresh_seconds: i64,
}

/// `/pot/…`, outside the API: only yt-dlp's plugin, with the key.
pub fn plugin_routes() -> Router<Arc<App>> {
    Router::new().route("/pot/mint", post(mint))
}

/// `/api/v1/pot…`: administrators (their browsers mint; a token they made up could only break downloads).
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/pot", get(status)).route("/pot/next", get(next)).route("/pot/{id}", post(answer))
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(Deserialize)]
struct MintIn {
    content_binding: String,
    #[serde(default)]
    binding_type: Option<String>,
    #[serde(default)]
    context: Option<String>,
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    video_id: Option<String>,
}

async fn mint(State(app): State<Arc<App>>, headers: HeaderMap, Json(m): Json<MintIn>) -> Response {
    let Some(b) = &app.pot else { return err(StatusCode::NOT_FOUND, "the PO-token broker is off") };
    let key = headers.get("x-tubekeep-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    if !same(key, &b.link.key) {
        return err(StatusCode::FORBIDDEN, "wrong key");
    }
    if m.content_binding.is_empty() || m.content_binding.len() > 4096 {
        return err(StatusCode::BAD_REQUEST, "no content binding");
    }
    let job = Job {
        id: 0,
        content_binding: m.content_binding,
        binding_type: m.binding_type,
        context: m.context,
        client: m.client,
        video_id: m.video_id,
    };
    match b.mint(job).await {
        Ok(token) => Json(serde_json::json!({ "po_token": token })).into_response(),
        Err((status, message)) => err(status, &message),
    }
}

fn err(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

fn broker(app: &App) -> Result<&Broker, ApiError> {
    app.pot.as_deref().ok_or_else(|| ApiError::not_found("the PO-token broker is off on this server"))
}

async fn status(State(app): State<Arc<App>>, _: Admin) -> Result<Json<PotStatus>, ApiError> {
    Ok(Json(broker(&app)?.status()))
}

#[derive(Deserialize)]
struct NextQ {
    /// The extension asks once without waiting when it starts (to say it is here).
    #[serde(default)]
    wait: Option<bool>,
}

async fn next(State(app): State<Arc<App>>, Admin(me): Admin, Query(q): Query<NextQ>) -> Result<Response, ApiError> {
    let b = broker(&app)?;
    if q.wait == Some(false) {
        b.link.browser_seen.store(now(), Ordering::Relaxed);
        b.lock().browser_user = Some(me.name.clone());
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    Ok(match b.next(&me.name).await {
        Some(job) => Json(job).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

#[derive(Deserialize)]
struct AnswerIn {
    #[serde(default)]
    po_token: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

async fn answer(State(app): State<Arc<App>>, _: Admin, Path(id): Path<u64>, Json(a): Json<AnswerIn>) -> Result<StatusCode, ApiError> {
    let b = broker(&app)?;
    let result = match (a.po_token.filter(|t| !t.is_empty()), a.error) {
        (Some(t), _) if t.len() <= 4096 && t.bytes().all(|c| c.is_ascii_graphic()) => Ok(t),
        (Some(_), _) => Err("the browser sent something that is not a token".to_owned()),
        (None, e) => Err(e.unwrap_or_else(|| "no token".to_owned())),
    };
    if b.answer(id, result) { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found("that request is no longer waiting")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broker() -> Arc<Broker> {
        Arc::new(Broker::new(PotBroker::new("http://127.0.0.1:1/pot".into(), "k".into())))
    }

    #[tokio::test]
    async fn no_browser_means_no_wait() {
        let b = broker();
        let job = Job { id: 0, content_binding: "vd".into(), binding_type: None, context: None, client: None, video_id: None };
        let t = std::time::Instant::now();
        assert_eq!(b.mint(job).await.map_err(|e| e.0), Err(StatusCode::SERVICE_UNAVAILABLE));
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn a_waiting_browser_mints() {
        let b = broker();
        b.link.browser_seen.store(now(), Ordering::Relaxed);
        let browser = {
            let b = Arc::clone(&b);
            tokio::spawn(async move {
                let job = b.next("alneb").await.expect("a job");
                assert_eq!(job.content_binding, "vd");
                assert!(b.answer(job.id, Ok("tok".into())));
            })
        };
        let job = Job { id: 0, content_binding: "vd".into(), binding_type: None, context: None, client: None, video_id: None };
        assert_eq!(b.mint(job).await.map_err(|e| e.1), Ok("tok".into()));
        browser.await.expect("browser task");
        let s = b.status();
        assert_eq!((s.minted, s.browser_user.as_deref(), s.browser_ready), (1, Some("alneb"), true));
    }

    #[tokio::test]
    async fn a_browser_error_is_kept() {
        let b = broker();
        b.link.browser_seen.store(now(), Ordering::Relaxed);
        let bb = Arc::clone(&b);
        tokio::spawn(async move {
            let job = bb.next("alneb").await.expect("a job");
            bb.answer(job.id, Err("WebPoClient not found".into()));
        });
        let job = Job { id: 0, content_binding: "vd".into(), binding_type: None, context: None, client: None, video_id: None };
        assert_eq!(b.mint(job).await.map_err(|e| e.0), Err(StatusCode::BAD_GATEWAY));
        assert!(b.status().last_error.is_some_and(|e| e.message.contains("WebPoClient")));
    }
}

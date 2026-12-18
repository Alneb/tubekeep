//! tubekeep's HTTP server: API v1 for the UI and the extension, media streaming with Range,
//! and the runner's events live over SSE. The API is documented in `docs/API.md`.
//!
//! - **Who is asking**: tubekeep's own login (default), or a reverse proxy's `Remote-User` (for example
//!   Authelia) with `--auth proxy`. One mode per server, never mixed ([`auth`]).
//! - **One runner per library**: downloads and refreshes run on one background thread ([`worker`]), under the
//!   same lock the CLI takes, so a `tubekeep run` in a shell and the server never download at once.
//! - SQLite calls are short and run on tokio's blocking pool, behind one connection for requests; the worker
//!   has its own connection (WAL lets them overlap).

use axum::Router;
use axum::http::{HeaderName, HeaderValue};
use axum::routing::get;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use tower_http::set_header::SetResponseHeaderLayer;
use tubekeep_files::Library;
use tubekeep_jobs::{Config, Sources};
use tubekeep_store::Store;

mod account;
mod api;
mod auth;
mod delete;
mod error;
pub mod jellyfin;
pub mod login;
mod media;
mod notify;
mod playlists;
mod schedule;
mod settings;
mod subs;
mod tokens;
mod transcripts;
mod watch;
mod web;
pub mod worker;

pub use auth::{Auth, Cidr, Proxy, User, Via, valid_name};
pub use error::ApiError;
pub use tokens::new_api_token;
pub use tubekeep_store::TokenScope;
use worker::Worker;

/// Everything `serve` needs; the CLI fills it from its flags.
pub struct ServerConfig {
    pub library: PathBuf,
    /// The index; `None` = the library's default (`.tubekeep/index.db`).
    pub db: Option<PathBuf>,
    pub listen: SocketAddr,
    pub auth: Auth,
    /// The cookies file Settings → Cookies writes (default `<library>/.tubekeep/cookies.txt`); give yt-dlp the same path.
    pub cookies: Option<PathBuf>,
}

/// Shared by every request.
pub struct App {
    store: Mutex<Store>,
    library: Library,
    auth: Auth,
    worker: Worker,
    throttle: login::Throttle,
    /// yt-dlp and the community services, for requests that need YouTube's answer at once (subscribing).
    sources: Arc<dyn Sources + Send + Sync>,
    cookies: PathBuf,
    /// The index file, for tasks that open a connection of their own (the Jellyfin sync).
    db_path: PathBuf,
    /// The transcript index's thread (`full:` search).
    transcripts: Arc<transcripts::Indexer>,
}

impl App {
    /// Runs `f` with the request connection on the blocking pool (SQLite calls block).
    async fn db<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Store) -> Result<T, tubekeep_store::StoreError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let app = Arc::clone(self);
        tokio::task::spawn_blocking(move || f(&app.store.lock().unwrap_or_else(PoisonError::into_inner)))
            .await
            .map_err(|e| ApiError::internal(format!("database task: {e}")))?
            .map_err(ApiError::from)
    }
}

/// The `X-Start-Timestamp` header on every response: the UI reloads itself when it changes (an upgrade).
pub const START_HEADER: &str = "x-start-timestamp";

/// Builds the app: opens the index, starts the worker thread, returns the router.
pub fn build(cfg: &ServerConfig, sources: Arc<dyn Sources + Send + Sync>) -> Result<(Router, Arc<App>), String> {
    let library = Library::new(&cfg.library);
    let db = cfg.db.clone().unwrap_or_else(|| library.index_db());
    if let Some(parent) = db.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let store = Store::open(&db).map_err(|e| format!("{}: {e}", db.display()))?;
    let transcripts = Arc::new(transcripts::Indexer::start(cfg.library.clone(), db.clone()));
    let worker = Worker::start(
        Library::new(&cfg.library),
        db.clone(),
        Arc::clone(&sources),
        Config::new(library.work_dir()),
        Arc::clone(&transcripts),
    )?;
    let cookies = cfg.cookies.clone().unwrap_or_else(|| library.cookies_path());
    let app = Arc::new(App {
        store: Mutex::new(store),
        library,
        auth: cfg.auth.clone(),
        worker,
        throttle: login::Throttle::default(),
        sources,
        cookies,
        db_path: db.clone(),
        transcripts,
    });
    schedule::start(Arc::downgrade(&app), Library::new(&cfg.library), db)?;
    let started = jiff::Timestamp::now().as_second().to_string();
    let router = Router::new()
        .route("/health", get(|| async { "ok" }))
        .nest(
            "/api/v1",
            api::routes()
                .merge(account::routes())
                .merge(tokens::routes())
                .merge(settings::routes())
                .merge(subs::routes())
                .merge(playlists::routes())
                .merge(jellyfin::routes()),
        )
        .route("/media/{id}", get(media::media))
        .route("/thumb/{id}", get(media::thumb))
        .route("/channel-art/{id}/{kind}", get(media::channel_art))
        .route("/subs/{id}/{file}", get(watch::subtitle))
        .fallback(web::serve)
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static(START_HEADER),
            HeaderValue::from_str(&started).map_err(|e| e.to_string())?,
        ))
        .with_state(Arc::clone(&app));
    Ok((router, app))
}

/// Serves until Ctrl-C / SIGTERM; a running download is stopped cleanly (it resumes next time).
pub fn serve(cfg: ServerConfig, sources: Arc<dyn Sources + Send + Sync>) -> Result<(), String> {
    let (router, app) = build(&cfg, sources)?;
    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("tokio: {e}"))?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(cfg.listen).await.map_err(|e| format!("{}: {e}", cfg.listen))?;
        eprintln!("[serve] listening on http://{} · library {}", cfg.listen, cfg.library.display());
        eprintln!("[serve] {}", app.auth.describe());
        // Catches up on subtitles added or changed while the server was off (the first time: all of them).
        app.transcripts.poke();
        if let Some(line) = app.library.load_settings().ok().and_then(|s| jellyfin::describe(&s.jellyfin, jellyfin::has_token())) {
            eprintln!("[jellyfin] {line}");
        }
        if matches!(app.auth, Auth::Login) && app.db(|s| s.users()).await.map(|u| u.is_empty()).unwrap_or(false) {
            eprintln!("[serve] WARNING: no accounts yet, nobody can sign in. Create one: tubekeep user add <name> --admin");
        }
        // The peer's address is what `--trusted-proxy` checks.
        axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(async move {
                shutdown_signal().await;
                eprintln!("[serve] shutting down; stopping the runner");
                app.worker.stop();
            })
            .await
            .map_err(|e| format!("server: {e}"))
    })
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}

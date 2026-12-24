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
mod background;
mod delete;
mod error;
mod files_job;
pub mod jellyfin;
pub mod login;
mod media;
mod notify;
mod own;
mod playlists;
pub mod pot;
mod schedule;
mod settings;
mod share;
mod subs;
mod tokens;
mod upkeep;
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
    /// The PO-token broker's link, shared with the yt-dlp that runs downloads (`None`: off).
    pub pot: Option<tubekeep_ytdlp::PotBroker>,
}

/// Shared by every request.
pub struct App {
    /// A few connections to the index: pages, pictures and the API no longer queue behind one another (SQLite in
    /// WAL mode lets readers run beside the one writer). Each request takes the first free one.
    stores: Vec<Mutex<Store>>,
    next_store: std::sync::atomic::AtomicUsize,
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
    upkeep: Arc<upkeep::Upkeep>,
    /// Uploads and the "Add videos here" folder.
    own: own::Own,
    /// yt-dlp asks a browser for PO tokens through this ([`pot`]).
    pot: Option<Arc<pot::Broker>>,
}

impl App {
    /// A free connection, or (all busy) the next one in turn, waited for.
    fn connection(&self) -> std::sync::MutexGuard<'_, Store> {
        for m in &self.stores {
            if let Ok(g) = m.try_lock() {
                return g;
            }
        }
        let i = self.next_store.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % self.stores.len();
        self.stores[i].lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `f` with the request connection on the blocking pool (SQLite calls block).
    async fn db<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Store) -> Result<T, tubekeep_store::StoreError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let app = Arc::clone(self);
        tokio::task::spawn_blocking(move || f(&app.connection()))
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
    const CONNECTIONS: usize = 4;
    let stores = (0..CONNECTIONS)
        .map(|_| Store::open(&db).map(Mutex::new).map_err(|e| format!("{}: {e}", db.display())))
        .collect::<Result<Vec<_>, _>>()?;
    let upkeep = Arc::new(upkeep::Upkeep::start(cfg.library.clone(), db.clone()));
    files_job::start(cfg.library.clone(), db.clone());
    let worker =
        Worker::start(Library::new(&cfg.library), db.clone(), Arc::clone(&sources), Config::new(library.work_dir()), Arc::clone(&upkeep))?;
    let cookies = cfg.cookies.clone().unwrap_or_else(|| library.cookies_path());
    let own = own::Own::new(&library);
    let app = Arc::new(App {
        stores,
        next_store: std::sync::atomic::AtomicUsize::new(0),
        library,
        auth: cfg.auth.clone(),
        worker,
        throttle: login::Throttle::default(),
        sources,
        cookies,
        db_path: db.clone(),
        upkeep,
        own,
        pot: cfg.pot.clone().map(|l| Arc::new(pot::Broker::new(l))),
    });
    own::start(&app, db.clone());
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
                .merge(own::routes())
                .merge(jellyfin::routes())
                .merge(pot::routes())
                .merge(share::api_routes()),
        )
        .merge(pot::plugin_routes())
        // The public pages: no sign-in (docs/SHARING.md).
        .merge(share::routes())
        .route("/media/{id}", get(media::media))
        .route("/thumb/{id}", get(media::thumb))
        .route("/thumb/{id}/at/{second}", get(media::chapter_frame))
        .route("/cover/{id}", get(media::queue_cover))
        .route("/channel-art/{id}/{kind}", get(media::channel_art))
        .route("/subs/{id}/{file}", get(watch::subtitle))
        .fallback(web::serve)
        // JSON, the UI's script and styles, subtitles: compressed (brotli or gzip, as the browser asks). Pictures,
        // video and sound are compressed already, and a video's byte ranges must stay as they are.
        .layer(tower_http::compression::CompressionLayer::new().compress_when({
            use tower_http::compression::Predicate as _;
            tower_http::compression::predicate::DefaultPredicate::new()
                .and(tower_http::compression::predicate::NotForContentType::const_new("video/"))
                .and(tower_http::compression::predicate::NotForContentType::const_new("audio/"))
        }))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static(START_HEADER),
            HeaderValue::from_str(&started).map_err(|e| e.to_string())?,
        ))
        .with_state(Arc::clone(&app));
    Ok((router, app))
}

/// Serves until Ctrl-C / SIGTERM; a running download is stopped cleanly (it resumes next time).
pub fn serve(cfg: ServerConfig, sources: Arc<dyn Sources + Send + Sync>) -> Result<(), String> {
    // What went wrong before a restart stays on the Problems page.
    tubekeep_core::problems::keep_in(&Library::new(&cfg.library).state_dir().join("problems.json"));
    let (router, app) = build(&cfg, sources)?;
    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("tokio: {e}"))?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(cfg.listen).await.map_err(|e| format!("{}: {e}", cfg.listen))?;
        eprintln!("[serve] tubekeep {} listening on http://{} · library {}", env!("CARGO_PKG_VERSION"), cfg.listen, cfg.library.display());
        eprintln!("[serve] {}", app.auth.describe());
        // Catches up on subtitles added or changed while the server was off (the first time: all of them).
        app.upkeep.poke();
        if let Some(line) = app.library.load_settings().ok().and_then(|s| jellyfin::describe(&s.jellyfin, jellyfin::has_token())) {
            eprintln!("[jellyfin] {line}");
        }
        if matches!(app.auth, Auth::Login) && app.db(|s| s.users()).await.map(|u| u.is_empty()).unwrap_or(false) {
            eprintln!("[serve] WARNING: no accounts yet, nobody can sign in. Create one: tubekeep user add <name> --admin");
        }
        // The peer's address is what `--trusted-proxy` checks. On SIGTERM the runner is told to stop, and the
        // process ends once it has (at most STOP_WAIT): not when every connection closed, since each open page
        // holds its live-events stream, so podman's 10 s ran out and the stop ended in SIGKILL every time.
        let stopping = Arc::new(tokio::sync::Notify::new());
        let told = Arc::clone(&stopping);
        let worker = Arc::clone(&app);
        let server = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(async move {
            shutdown_signal().await;
            eprintln!("[serve] shutting down; stopping the runner");
            app.worker.shutdown();
            told.notify_one();
        });
        tokio::select! {
            r = std::future::IntoFuture::into_future(server) => r.map_err(|e| format!("server: {e}")),
            () = async {
                stopping.notified().await;
                let since = std::time::Instant::now();
                while worker.worker.status().running.is_some() && since.elapsed() < STOP_WAIT {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            } => {
                eprintln!("[serve] stopped");
                Ok(())
            }
        }
    })?;
    // The blocking pool may hold a long ffprobe/ffmpeg wait; the process ends anyway.
    rt.shutdown_timeout(std::time::Duration::from_millis(500));
    Ok(())
}

/// How long a stop waits for the runner to end its current step (podman kills after 10 s).
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(7);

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

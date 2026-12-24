//! The user's own videos over the API (docs/MANUAL.md): what a folder's names say, uploads in pieces, later edits; and
//! the thread that takes in what was uploaded and what lies in the library's "Add videos here" folder.

use crate::auth::{Admin, User};
use crate::background::{self, State as Doing};
use crate::{ApiError, App};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};
use tubekeep_core::{Availability, ChannelId, VideoId, YtVideoId};
use tubekeep_files::{ADD_DIR, Library};
use tubekeep_own::edit::{self, Change, EditError, Picture};
use tubekeep_own::folder::{self, Status, Watch};
use tubekeep_own::upload::{Dest, MAX_PIECE, UploadError, Uploads, View};
use tubekeep_own::{Found, Looked, Plan, Shelf, TakeError, Wish};
use tubekeep_store::Store;
use tubekeep_ytdlp::{CookieReason, YtError};

const ID: &str = "own";
const NAME: &str = "Your own videos";
/// How often the folder is looked at.
const EVERY: Duration = Duration::from_secs(20);
const MAX_PICTURE: usize = 32 << 20;

/// What the requests and the thread share.
pub struct Own {
    uploads: Uploads,
    folder: Mutex<Vec<Status>>,
    /// Somebody pressed "Look again": refused files get another try.
    again: AtomicBool,
    wake: Mutex<Option<Sender<()>>>,
}

impl Own {
    pub fn new(library: &Library) -> Own {
        Own { uploads: Uploads::new(library), folder: Mutex::default(), again: AtomicBool::new(false), wake: Mutex::new(None) }
    }

    fn wake(&self) {
        if let Some(tx) = self.wake.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            let _ = tx.send(());
        }
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/own", get(overview))
        .route("/own/plan", post(plan))
        .route("/own/folder/look", post(look))
        .route("/own/uploads", post(upload_start))
        .route("/own/uploads/{id}", delete(upload_remove))
        .route("/own/uploads/{id}/again", post(upload_again))
        .route("/own/uploads/{id}/{n}", put(upload_piece).layer(DefaultBodyLimit::max(MAX_PIECE)))
        .route("/own/videos/{id}", patch(video_edit))
        .route("/own/videos/{id}/picture", put(video_picture).layer(DefaultBodyLimit::max(MAX_PICTURE)))
        .route("/own/videos/{id}/frame", post(video_frame))
        .route("/own/channels/{id}", patch(channel_edit))
        .route("/own/channels/{id}/picture", put(channel_picture).layer(DefaultBodyLimit::max(MAX_PICTURE)))
}

// ---- the thread ----

/// Starts the thread that takes videos in, one at a time.
pub fn start(app: &Arc<App>, db: std::path::PathBuf) {
    let (tx, rx) = channel::<()>();
    *app.own.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(tx);
    let (weak, root) = (Arc::downgrade(app), app.library.root.clone());
    let spawned = std::thread::Builder::new().name("tubekeep-own".into()).spawn(move || {
        let library = Library::new(root);
        match folder::prepare(&library) {
            Ok(_) => idle(),
            Err(e) => tubekeep_core::problems::report("own videos", format!("the folder \"{ADD_DIR}\" could not be made: {e}"), vec![]),
        }
        let mut watch = Watch::default();
        while wait(&rx) {
            let Some(app) = weak.upgrade() else { return };
            match Store::open(&db) {
                Ok(store) => pass(&app, &weak, &library, &store, &mut watch),
                Err(e) => tubekeep_core::problems::report("own videos", format!("{}: {e}", db.display()), vec![]),
            }
        }
    });
    if let Err(e) = spawned {
        tubekeep_core::problems::report("own videos", format!("thread: {e}"), vec![]);
    }
}

/// Until the next look; `false` when the server is going.
fn wait(rx: &Receiver<()>) -> bool {
    let go = !matches!(rx.recv_timeout(EVERY), Err(RecvTimeoutError::Disconnected));
    while rx.try_recv().is_ok() {}
    go
}

fn idle() {
    background::update(ID, NAME, |j| {
        j.state = Doing::Idle;
        j.detail = format!("Looks into the library's folder \"{ADD_DIR}\" by itself.");
    });
}

fn taking(title: &str) {
    background::update(ID, NAME, |j| {
        j.state = Doing::Running;
        j.detail = format!("Adding {title}");
    });
}

fn pass(app: &App, going: &Weak<App>, library: &Library, store: &Store, watch: &mut Watch) {
    let own = &app.own;
    let shelf = Shelf { library, store, youtube: &|id| ask(app, id) };
    // Only this thread's own handle left: the server is going.
    let stop = || going.strong_count() <= 1;
    own.uploads.clean();
    let mut added = own.uploads.take_ready(&shelf, &stop, &mut |title| title.map_or((), taking));
    if own.again.swap(false, Ordering::SeqCst) {
        watch.again();
    }
    added += watch.look(&shelf, Instant::now(), &stop, &mut |w, title| {
        *own.folder.lock().unwrap_or_else(PoisonError::into_inner) = w.status();
        if let Some(t) = title {
            taking(t);
        }
    });
    *own.folder.lock().unwrap_or_else(PoisonError::into_inner) = watch.status();
    idle();
    if added > 0 {
        eprintln!("[own] {added} videos added");
        app.upkeep.poke();
        crate::files_job::poke();
        crate::jellyfin::scan_after_downloads(library);
    }
}

/// YouTube's word on an id found in a file's name. Not asked while it wants to be left alone.
fn ask(app: &App, id: &YtVideoId) -> Looked {
    if app.worker.status().blocked_until.is_some_and(|u| u > tubekeep_jobs::unix_now()) {
        return Looked::NotNow("it asked tubekeep to slow down".into());
    }
    match app.sources.metadata(id, None) {
        Ok(p) => Looked::Found(Box::new(p.json)),
        Err(YtError::Unavailable(a)) => Looked::Gone(a),
        // It is there, for grown-ups with an account: nothing more will be learnt by waiting.
        Err(YtError::NeedsCookies(CookieReason::AgeRestricted)) => Looked::Gone(Availability::AgeRestricted),
        Err(e) => Looked::NotNow(e.to_string()),
    }
}

// ---- adding ----

#[derive(Serialize)]
struct FolderOut {
    name: &'static str,
    settle_s: u64,
    folders: Vec<Status>,
}

#[derive(Serialize)]
struct Overview {
    /// For administrators: they are the ones who reach the library's disk.
    folder: Option<FolderOut>,
    /// The asking user's uploads; an administrator sees everyone's.
    uploads: Vec<View>,
    /// The size of a piece to start with.
    piece: usize,
}

async fn overview(State(app): State<Arc<App>>, user: User) -> Result<Json<Overview>, ApiError> {
    blocking(move || {
        let own = &app.own;
        let uploads = own.uploads.list().iter().filter(|u| user.admin || u.user == user.name).map(|u| own.uploads.view(u)).collect();
        let folder = user.admin.then(|| FolderOut {
            name: ADD_DIR,
            settle_s: folder::SETTLE.as_secs(),
            folders: own.folder.lock().unwrap_or_else(PoisonError::into_inner).clone(),
        });
        Ok(Json(Overview { folder, uploads, piece: 8 << 20 }))
    })
    .await
}

async fn look(State(app): State<Arc<App>>, _: Admin) -> StatusCode {
    app.own.again.store(true, Ordering::SeqCst);
    app.own.wake();
    StatusCode::ACCEPTED
}

#[derive(Deserialize)]
struct PlanIn {
    files: Vec<Found>,
}

/// What one dropped folder would become.
#[derive(Serialize)]
struct Group {
    /// The folder's name; empty for files dropped on their own.
    folder: String,
    /// The library's channel of that name.
    channel: Option<ChannelRef>,
    #[serde(flatten)]
    plan: Plan,
}

#[derive(Serialize)]
struct ChannelRef {
    id: ChannelId,
    name: String,
}

/// Reads the names of chosen files: one group per folder at the top. Nothing is kept.
async fn plan(State(app): State<Arc<App>>, _: User, Json(b): Json<PlanIn>) -> Result<Json<Vec<Group>>, ApiError> {
    let mut groups: BTreeMap<String, Vec<Found>> = BTreeMap::new();
    for f in b.files {
        let folder = f.name.split_once('/').map(|(d, _)| d.to_owned()).unwrap_or_default();
        groups.entry(folder).or_default().push(f);
    }
    with_shelf(&app, move |shelf| {
        groups
            .into_iter()
            .map(|(folder, files)| {
                let known = if folder.is_empty() { None } else { Some(shelf.channel(&folder).map_err(taking_failed)?).filter(|c| !c.new) };
                Ok(Group { plan: tubekeep_own::plan(&files), channel: known.map(|c| ChannelRef { id: c.id, name: c.name }), folder })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Json)
    })
    .await
}

#[derive(Deserialize)]
struct StartIn {
    /// `{"channel": "<id>"}` or `{"name": "…"}`.
    into: Dest,
    files: Vec<Found>,
    /// What the user typed over the guesses, by the video's file name.
    #[serde(default)]
    wishes: BTreeMap<String, Wish>,
}

/// Any signed-in user may add videos, as with links.
async fn upload_start(State(app): State<Arc<App>>, user: User, Json(b): Json<StartIn>) -> Result<(StatusCode, Json<View>), ApiError> {
    blocking(move || {
        let up = &app.own.uploads;
        let u = up.start(&app.library, &user.name, b.into, b.files, b.wishes)?;
        Ok((StatusCode::CREATED, Json(up.view(&u))))
    })
    .await
}

/// The upload is this user's, or an administrator asks. Others learn nothing, not even that it exists.
fn mine(app: &App, user: &User, id: &str) -> Result<(), ApiError> {
    let u = app.own.uploads.get(id)?;
    if user.admin || u.user == user.name { Ok(()) } else { Err(UploadError::NotFound.into()) }
}

#[derive(Deserialize)]
struct At {
    offset: u64,
}

/// A piece of file `n`, the body as it is. 200 `{"have": bytes}`; 409 with the same when the file has another length
/// (go on there).
async fn upload_piece(
    State(app): State<Arc<App>>,
    user: User,
    Path((id, n)): Path<(String, usize)>,
    Query(at): Query<At>,
    body: Bytes,
) -> Result<Response, ApiError> {
    blocking(move || {
        mine(&app, &user, &id)?;
        match app.own.uploads.append(&id, n, at.offset, &body) {
            Ok(have) => {
                app.own.wake_if_whole(&id, n, have);
                Ok(Json(serde_json::json!({ "have": have })).into_response())
            }
            Err(UploadError::Offset(have)) => {
                let error = UploadError::Offset(have).to_string();
                Ok((StatusCode::CONFLICT, Json(serde_json::json!({ "have": have, "error": error }))).into_response())
            }
            Err(e) => Err(e.into()),
        }
    })
    .await
}

impl Own {
    fn wake_if_whole(&self, id: &str, n: usize, have: u64) {
        if self.uploads.get(id).is_ok_and(|u| u.files.get(n).is_some_and(|f| f.size == have)) {
            self.wake();
        }
    }
}

async fn upload_remove(State(app): State<Arc<App>>, user: User, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    blocking(move || {
        mine(&app, &user, &id)?;
        app.own.uploads.remove(&id)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[derive(Deserialize, Default)]
struct AgainIn {
    /// The ids in the names are not YouTube's.
    #[serde(default)]
    not_youtube: bool,
}

/// Tries the videos that failed once more.
async fn upload_again(
    State(app): State<Arc<App>>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<AgainIn>,
) -> Result<StatusCode, ApiError> {
    blocking(move || {
        mine(&app, &user, &id)?;
        app.own.uploads.again(&id, b.not_youtube)?;
        app.own.wake();
        Ok(StatusCode::ACCEPTED)
    })
    .await
}

// ---- changing (administrators, as deleting) ----

#[derive(Deserialize)]
struct EditIn {
    #[serde(flatten)]
    change: Change,
    /// Another channel, as in an upload.
    into: Option<Dest>,
}

async fn video_edit(State(app): State<Arc<App>>, _: Admin, Path(id): Path<String>, Json(b): Json<EditIn>) -> Result<StatusCode, ApiError> {
    let id = crate::api::parse_video(&id)?;
    with_shelf(&app, move |shelf| {
        edit::video(shelf.library, shelf.store, &id, &b.change)?;
        if let Some(to) = &b.into {
            edit::move_video(shelf.library, shelf.store, &id, &to.find(shelf).map_err(taking_failed)?)?;
        }
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn video_picture(State(app): State<Arc<App>>, _: Admin, Path(id): Path<String>, body: Bytes) -> Result<StatusCode, ApiError> {
    set_picture(&app, crate::api::parse_video(&id)?, Picture::Bytes(body.to_vec())).await
}

#[derive(Deserialize)]
struct FrameIn {
    /// Seconds from the start.
    at: f64,
}

async fn video_frame(
    State(app): State<Arc<App>>,
    _: Admin,
    Path(id): Path<String>,
    Json(b): Json<FrameIn>,
) -> Result<StatusCode, ApiError> {
    if !b.at.is_finite() {
        return Err(ApiError::bad_request("at is a number of seconds"));
    }
    set_picture(&app, crate::api::parse_video(&id)?, Picture::Frame(b.at)).await
}

async fn set_picture(app: &Arc<App>, id: VideoId, picture: Picture) -> Result<StatusCode, ApiError> {
    let r = with_shelf(app, move |shelf| Ok(edit::video_picture(shelf.library, shelf.store, &id, picture)?)).await;
    app.upkeep.poke();
    r.map(|()| StatusCode::NO_CONTENT)
}

fn channel_id(s: &str) -> Result<ChannelId, ApiError> {
    s.parse().map_err(|_| ApiError::not_found("no such channel"))
}

#[derive(Deserialize)]
struct ChannelIn {
    name: String,
}

async fn channel_edit(
    State(app): State<Arc<App>>,
    _: Admin,
    Path(id): Path<String>,
    Json(b): Json<ChannelIn>,
) -> Result<StatusCode, ApiError> {
    let id = channel_id(&id)?;
    with_shelf(&app, move |shelf| Ok(edit::channel_name(shelf.library, shelf.store, &id, &b.name)?)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn channel_picture(State(app): State<Arc<App>>, _: Admin, Path(id): Path<String>, body: Bytes) -> Result<StatusCode, ApiError> {
    let id = channel_id(&id)?;
    with_shelf(&app, move |shelf| Ok(edit::channel_picture(shelf.library, shelf.store, &id, &body)?)).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- helpers ----

/// Files and SQLite block: off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, ApiError> + Send + 'static) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ApiError::internal(format!("file task: {e}")))?
}

/// Runs `f` on the library with an index connection of its own: an edit rewrites files, too long to keep one of the
/// few the pages share.
async fn with_shelf<T: Send + 'static>(
    app: &Arc<App>,
    f: impl FnOnce(&Shelf<'_>) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let app = Arc::clone(app);
    blocking(move || {
        let store = Store::open(&app.db_path)?;
        let youtube = |_: &YtVideoId| Looked::NotNow("not asked here".into());
        f(&Shelf { library: &app.library, store: &store, youtube: &youtube })
    })
    .await
}

fn taking_failed(e: TakeError) -> ApiError {
    ApiError::conflict(e.to_string())
}

impl From<UploadError> for ApiError {
    fn from(e: UploadError) -> ApiError {
        let m = e.to_string();
        match e {
            UploadError::NotFound => ApiError::not_found(m),
            UploadError::Offset(_) => ApiError::conflict(m),
            UploadError::Bad(_) => ApiError::bad_request(m),
            UploadError::NoRoom(_) => ApiError::new(StatusCode::INSUFFICIENT_STORAGE, m),
            UploadError::Io(_) => ApiError::internal(m),
        }
    }
}

impl From<EditError> for ApiError {
    fn from(e: EditError) -> ApiError {
        let m = e.to_string();
        match e {
            EditError::NotFound => ApiError::not_found(m),
            EditError::NotOwn | EditError::Bad(_) => ApiError::bad_request(m),
            EditError::Failed(_) => ApiError::internal(m),
        }
    }
}

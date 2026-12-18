//! Playlists over the API.
//!
//! - `GET    /api/v1/playlists`              YouTube's playlists and the asking user's own (own first)
//! - `POST   /api/v1/playlists`              `{title, videos?}`: a new playlist of the user's → `{id}`
//! - `GET    /api/v1/playlists/{id}`         one playlist with its items in order (entries not archived included)
//! - `PATCH  /api/v1/playlists/{id}`         `{title?, description?}` (own playlists)
//! - `DELETE /api/v1/playlists/{id}`         (own playlists; the videos stay)
//! - `PUT    /api/v1/playlists/{id}/items`   `{videos: [id…]}`: the whole new order (add, remove, move)
//!
//! A user playlist that is not the asker's answers 404, like one that does not exist. YouTube's are read-only.

use crate::api::{Card, parse_video};
use crate::auth::User;
use crate::{ApiError, App};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tubekeep_files::now_rfc3339;
use tubekeep_store::{PlaylistItem, PlaylistRow};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/playlists", get(list).post(create))
        .route("/playlists/{id}", get(one).patch(edit).delete(remove))
        .route("/playlists/{id}/items", put(set_items))
}

const MAX_ITEMS: usize = 5000;

#[derive(Serialize)]
pub struct PlaylistOut {
    id: String,
    kind: String,
    /// The asking user's own (they may change it).
    mine: bool,
    title: String,
    description: String,
    channel_id: Option<String>,
    channel_name: Option<String>,
    updated_at: String,
    items: usize,
    held: usize,
    thumb_url: Option<String>,
}

impl From<PlaylistRow> for PlaylistOut {
    fn from(p: PlaylistRow) -> PlaylistOut {
        PlaylistOut {
            mine: p.kind == "user",
            thumb_url: p.cover.map(|v| format!("/thumb/{v}")),
            id: p.id,
            kind: p.kind,
            title: p.title,
            description: p.description,
            channel_id: p.channel_id,
            channel_name: p.channel_name,
            updated_at: p.updated_at,
            items: p.items,
            held: p.held,
        }
    }
}

#[derive(Serialize)]
struct ItemOut {
    pos: usize,
    id: String,
    title: String,
    channel_name: Option<String>,
    /// The archived video, or null when the archive does not hold this entry.
    card: Option<Card>,
}

impl From<PlaylistItem> for ItemOut {
    fn from(i: PlaylistItem) -> ItemOut {
        ItemOut { pos: i.pos, id: i.video_id, title: i.title, channel_name: i.channel_name, card: i.video.map(Card::from) }
    }
}

#[derive(Serialize)]
struct OneOut {
    #[serde(flatten)]
    playlist: PlaylistOut,
    entries: Vec<ItemOut>,
}

async fn list(State(app): State<Arc<App>>, user: User) -> Result<Json<Vec<PlaylistOut>>, ApiError> {
    let rows = app.db(move |s| s.playlists(&user.name)).await?;
    Ok(Json(rows.into_iter().map(PlaylistOut::from).collect()))
}

async fn one(State(app): State<Arc<App>>, user: User, Path(id): Path<String>) -> Result<Json<OneOut>, ApiError> {
    let found = app.db(move |s| s.playlist(&user.name, &id)).await?;
    let (p, items) = found.ok_or_else(|| ApiError::not_found("no such playlist"))?;
    Ok(Json(OneOut { playlist: p.into(), entries: items.into_iter().map(ItemOut::from).collect() }))
}

#[derive(Deserialize)]
struct CreateIn {
    title: String,
    #[serde(default)]
    videos: Vec<String>,
}

#[derive(Serialize)]
struct Created {
    id: String,
}

fn title_of(t: &str) -> Result<String, ApiError> {
    let t = t.trim();
    if t.is_empty() || t.chars().count() > 200 {
        return Err(ApiError::bad_request("a playlist needs a title of 1 to 200 characters"));
    }
    Ok(t.to_owned())
}

fn videos_of(ids: &[String]) -> Result<Vec<tubekeep_core::VideoId>, ApiError> {
    if ids.len() > MAX_ITEMS {
        return Err(ApiError::bad_request(format!("at most {MAX_ITEMS} videos in a playlist")));
    }
    ids.iter().map(|v| parse_video(v)).collect()
}

async fn create(State(app): State<Arc<App>>, user: User, Json(b): Json<CreateIn>) -> Result<(StatusCode, Json<Created>), ApiError> {
    let title = title_of(&b.title)?;
    let videos = videos_of(&b.videos)?;
    // `tk-` and lowercase: never the shape of a YouTube playlist id.
    let id = format!("tk-{}", &crate::login::new_token().0[..16]);
    let made = id.clone();
    let ok = app
        .db(move |s| {
            for v in &videos {
                if !s.contains(v)? {
                    return Ok(false);
                }
            }
            let now = now_rfc3339();
            s.playlist_create(&user.name, &made, &title, &now)?;
            s.playlist_set_items(&user.name, &made, &videos, &now)?;
            Ok(true)
        })
        .await?;
    if !ok {
        return Err(ApiError::bad_request("a video in the list is not in the library"));
    }
    Ok((StatusCode::CREATED, Json(Created { id })))
}

#[derive(Deserialize)]
struct EditIn {
    title: Option<String>,
    description: Option<String>,
}

async fn edit(State(app): State<Arc<App>>, user: User, Path(id): Path<String>, Json(b): Json<EditIn>) -> Result<StatusCode, ApiError> {
    let title = b.title.as_deref().map(title_of).transpose()?;
    if b.description.as_ref().is_some_and(|d| d.chars().count() > 5000) {
        return Err(ApiError::bad_request("the description is at most 5000 characters"));
    }
    let ok = app
        .db(move |s| {
            let Some((p, _)) = s.playlist(&user.name, &id)? else { return Ok(false) };
            if p.kind != "user" {
                return Ok(false);
            }
            s.playlist_edit(&user.name, &id, &title.unwrap_or(p.title), &b.description.unwrap_or(p.description), &now_rfc3339())
        })
        .await?;
    if ok { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found("no such playlist of yours")) }
}

async fn remove(State(app): State<Arc<App>>, user: User, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let ok = app.db(move |s| s.playlist_delete(&user.name, &id)).await?;
    if ok { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found("no such playlist of yours")) }
}

#[derive(Deserialize)]
struct ItemsIn {
    videos: Vec<String>,
}

async fn set_items(
    State(app): State<Arc<App>>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<ItemsIn>,
) -> Result<StatusCode, ApiError> {
    let videos = videos_of(&b.videos)?;
    let r = app
        .db(move |s| {
            for v in &videos {
                if !s.contains(v)? {
                    return Ok(Err(v.to_string()));
                }
            }
            s.playlist_set_items(&user.name, &id, &videos, &now_rfc3339()).map(Ok)
        })
        .await?;
    match r {
        Ok(true) => Ok(StatusCode::NO_CONTENT),
        Ok(false) => Err(ApiError::not_found("no such playlist of yours")),
        Err(v) => Err(ApiError::bad_request(format!("{v} is not in the library"))),
    }
}

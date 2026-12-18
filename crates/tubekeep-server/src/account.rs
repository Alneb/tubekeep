//! Signing in and out, and managing accounts, for the built-in login. In proxy mode these answer 409: the
//! proxy owns sign-in there.

use crate::auth::{Admin, Auth, User, Via, valid_name};
use crate::login::{self, new_token, set_cookie, token_digest, token_from_cookies};
use crate::{ApiError, App};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tubekeep_files::now_rfc3339;
use tubekeep_jobs::unix_now;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/auth", get(mode))
        .route("/login", post(sign_in))
        .route("/logout", post(sign_out))
        .route("/users", get(list).post(add))
        .route("/users/{name}", delete(remove))
        .route("/users/{name}/password", put(password))
}

fn login_mode(app: &App) -> Result<(), ApiError> {
    match app.auth {
        Auth::Login => Ok(()),
        Auth::Proxy(_) => Err(ApiError::conflict("this server signs in through its proxy; accounts are managed there")),
    }
}

/// Whether the client reached us over HTTPS (through a proxy that says so): then the cookie is `Secure`.
fn https(h: &HeaderMap) -> bool {
    h.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("https"))
}

#[derive(Serialize)]
struct Mode {
    /// `login`: show the sign-in page on 401; `proxy`: the proxy handles it.
    mode: &'static str,
}

/// Public: tells the UI what to do with a 401.
async fn mode(State(app): State<Arc<App>>) -> Json<Mode> {
    Json(Mode { mode: if matches!(app.auth, Auth::Login) { "login" } else { "proxy" } })
}

#[derive(Deserialize)]
struct SignIn {
    name: String,
    password: String,
}

async fn sign_in(State(app): State<Arc<App>>, headers: HeaderMap, Json(b): Json<SignIn>) -> Result<Response, ApiError> {
    login_mode(&app)?;
    let now = unix_now();
    if let Some(wait) = app.throttle.locked(&b.name, now) {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, format!("too many wrong passwords; try again in {wait} s")));
    }
    let name = b.name.clone();
    let creds = app.db(move |s| s.user_credentials(&name)).await?;
    let (hash, admin) = match &creds {
        Some((h, a)) => (Some(h.clone()), *a),
        None => (None, false),
    };
    // argon2 is deliberately slow: off the async threads.
    let ok = tokio::task::spawn_blocking(move || login::verify_password(&b.password, hash.as_deref()))
        .await
        .map_err(|e| ApiError::internal(format!("password check: {e}")))?;
    if !ok {
        app.throttle.failed(&b.name, now);
        eprintln!("[serve] failed sign-in for {:?}", b.name);
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "wrong name or password"));
    }
    app.throttle.succeeded(&b.name);
    let (token, digest) = new_token();
    let name = b.name.clone();
    app.db(move |s| s.session_add(&digest, &name, now, now + login::SESSION_SECONDS)).await?;
    eprintln!("[serve] {:?} signed in", b.name);
    Ok((
        [(header::SET_COOKIE, set_cookie(Some(&token), https(&headers)))],
        Json(User { name: b.name, admin, via: Via::Session, scope: tubekeep_store::TokenScope::Full }),
    )
        .into_response())
}

async fn sign_out(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Response, ApiError> {
    login_mode(&app)?;
    let token = headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(token_from_cookies).map(token_digest);
    if let Some(digest) = token {
        app.db(move |s| s.session_remove(&digest)).await?;
    }
    Ok(([(header::SET_COOKIE, set_cookie(None, https(&headers)))], StatusCode::NO_CONTENT).into_response())
}

#[derive(Serialize)]
struct AccountOut {
    name: String,
    admin: bool,
    created_at: String,
}

async fn list(State(app): State<Arc<App>>, _: Admin) -> Result<Json<Vec<AccountOut>>, ApiError> {
    login_mode(&app)?;
    let users = app.db(|s| s.users()).await?;
    Ok(Json(users.into_iter().map(|a| AccountOut { name: a.name, admin: a.admin, created_at: a.created_at }).collect()))
}

#[derive(Deserialize)]
struct NewAccount {
    name: String,
    password: String,
    #[serde(default)]
    admin: bool,
}

async fn hash(password: String) -> Result<String, ApiError> {
    tokio::task::spawn_blocking(move || login::hash_password(&password))
        .await
        .map_err(|e| ApiError::internal(format!("hashing: {e}")))?
        .map_err(ApiError::bad_request)
}

async fn add(State(app): State<Arc<App>>, _: Admin, Json(b): Json<NewAccount>) -> Result<StatusCode, ApiError> {
    login_mode(&app)?;
    if !valid_name(&b.name) {
        return Err(ApiError::bad_request("a name is 1–64 printable characters, without surrounding spaces"));
    }
    let h = hash(b.password).await?;
    let name = b.name.clone();
    if app.db(move |s| s.user_add(&name, &h, b.admin, &now_rfc3339())).await? {
        Ok(StatusCode::CREATED)
    } else {
        Err(ApiError::conflict(format!("{:?} already exists", b.name)))
    }
}

async fn remove(State(app): State<Arc<App>>, Admin(me): Admin, Path(name): Path<String>) -> Result<StatusCode, ApiError> {
    login_mode(&app)?;
    if name == me.name {
        return Err(ApiError::conflict("you cannot delete your own account (ask another administrator, or use the CLI)"));
    }
    if app.db(move |s| s.user_remove(&name)).await? { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found("no such account")) }
}

#[derive(Deserialize)]
struct NewPassword {
    password: String,
}

/// Your own password, or anyone's for an administrator. Signs the account out everywhere.
async fn password(
    State(app): State<Arc<App>>,
    me: User,
    Path(name): Path<String>,
    Json(b): Json<NewPassword>,
) -> Result<StatusCode, ApiError> {
    login_mode(&app)?;
    if matches!(me.via, Via::Token) {
        // A token (an app, a script) never takes over an account: passwords change from a signed-in browser.
        return Err(ApiError::new(StatusCode::FORBIDDEN, "an API token cannot change passwords; sign in to do it"));
    }
    if name != me.name && !me.admin {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "only an administrator can change someone else's password"));
    }
    let h = hash(b.password).await?;
    if app.db(move |s| s.user_set_password(&name, &h)).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("no such account"))
    }
}

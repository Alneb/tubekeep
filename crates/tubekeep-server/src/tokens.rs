//! API tokens: for the browser extension, scripts and plugins, which cannot sign in through a form or a proxy.
//! Sent as `Authorization: Bearer tk_…` (TubeArchivist's `Token tk_…` is accepted too). A token acts as its
//! owner, with the owner's rights read at each request, and works in both auth modes.
//!
//! - A scope may narrow it: `queue` only adds to the queue and reads it (a plugin that sends links), so a leaked
//!   one cannot delete anything.
//! - Only a value starting with `tk_` is a token: another `Authorization` (a proxy's OpenID bearer) is not ours.
//! - The secret is shown once, at creation; the index keeps only its SHA-256, like sessions.
//! - A token cannot make more tokens: a leaked one must not be able to outlive its revocation.
//! - A new password keeps tokens (each is revoked on its own); deleting the account removes them.

use crate::auth::{User, Via};
use crate::login::{new_token, token_digest};
use crate::{ApiError, App};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tubekeep_jobs::unix_now;
use tubekeep_store::{ApiToken, TokenScope};

/// Marks a tubekeep token, so it is recognisable in a leak scan or a pasted config.
pub const PREFIX: &str = "tk_";

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/tokens", get(list).post(add)).route("/tokens/{id}", delete(remove))
}

/// The token in an `Authorization` value: `Bearer tk_…` or `Token tk_…`; `None` for anything else.
pub fn from_authorization(value: &str) -> Option<&str> {
    let (scheme, token) = value.trim().split_once(' ')?;
    let token = token.trim();
    (["bearer", "token"].contains(&scheme.to_ascii_lowercase().as_str()) && token.starts_with(PREFIX)).then_some(token)
}

/// A fresh token and the digest the index keeps.
pub fn new_api_token() -> (String, String) {
    let token = format!("{PREFIX}{}", new_token().0);
    let digest = token_digest(&token);
    (token, digest)
}

fn rfc3339(unix: i64) -> String {
    jiff::Timestamp::from_second(unix).map(|t| t.to_string()).unwrap_or_default()
}

#[derive(Serialize)]
struct TokenOut {
    id: i64,
    user: String,
    label: String,
    created_at: String,
    last_used_at: Option<String>,
    scope: &'static str,
}

impl From<ApiToken> for TokenOut {
    fn from(t: ApiToken) -> TokenOut {
        TokenOut {
            id: t.id,
            user: t.user,
            label: t.label,
            created_at: rfc3339(t.created_at),
            last_used_at: t.last_used_at.map(rfc3339),
            scope: t.scope.as_str(),
        }
    }
}

#[derive(Deserialize)]
struct Which {
    /// An administrator sees everyone's tokens with `?all=true`.
    #[serde(default)]
    all: bool,
}

async fn list(State(app): State<Arc<App>>, me: User, Query(w): Query<Which>) -> Result<Json<Vec<TokenOut>>, ApiError> {
    if w.all && !me.admin {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "only an administrator can list everyone's tokens"));
    }
    let user = (!w.all).then_some(me.name);
    let list = app.db(move |s| s.tokens(user.as_deref())).await?;
    Ok(Json(list.into_iter().map(TokenOut::from).collect()))
}

#[derive(Deserialize)]
struct NewToken {
    label: String,
    /// `full` (default) or `queue`.
    scope: Option<String>,
}

#[derive(Serialize)]
struct Created {
    id: i64,
    label: String,
    scope: &'static str,
    /// The secret: shown this once, never again.
    token: String,
}

async fn add(State(app): State<Arc<App>>, me: User, Json(b): Json<NewToken>) -> Result<(StatusCode, Json<Created>), ApiError> {
    if me.via == Via::Token {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "a token cannot make tokens; sign in to make one"));
    }
    let label = b.label.trim().to_owned();
    if label.is_empty() || label.chars().count() > 100 || label.chars().any(char::is_control) {
        return Err(ApiError::bad_request("a label is 1–100 printable characters (what the token is for: \"firefox\")"));
    }
    let scope = match b.scope.as_deref() {
        None => TokenScope::Full,
        Some(s) => TokenScope::parse(s).ok_or_else(|| ApiError::bad_request(format!("scope is full or queue, not {s:?}")))?,
    };
    let (token, digest) = new_api_token();
    let l = label.clone();
    let id = app.db(move |s| s.token_add(&digest, &me.name, &l, scope, unix_now())).await?;
    Ok((StatusCode::CREATED, Json(Created { id, label, scope: scope.as_str(), token })))
}

/// Revokes your own token; an administrator may revoke anyone's.
async fn remove(State(app): State<Arc<App>>, me: User, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let user = (!me.admin).then_some(me.name);
    if app.db(move |s| s.token_remove(id, user.as_deref())).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("no such token"))
    }
}

#[cfg(test)]
mod tests {
    use super::{PREFIX, from_authorization, new_api_token};

    #[test]
    fn authorization_header() {
        let (t, _) = new_api_token();
        assert!(t.starts_with(PREFIX) && t.len() == PREFIX.len() + 64);
        assert_eq!(from_authorization(&format!("Bearer {t}")), Some(t.as_str()));
        assert_eq!(from_authorization(&format!("token  {t}")), Some(t.as_str()), "TubeArchivist's scheme, any case");
        assert_eq!(from_authorization("Basic dXNlcjpwdw=="), None);
        assert_eq!(from_authorization("Bearer abc"), None, "not ours");
    }
}

//! The Jellyfin sync from the server: every `jellyfin.every_minutes` from the scheduler, or when an
//! administrator asks (`POST /api/v1/jellyfin/sync`). One sync at a time; the last result is kept in the index
//! (`meta`) for Settings to show. The API key comes from the environment ([`TOKEN_ENV`]).

use crate::auth::Admin;
use crate::{ApiError, App};
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tubekeep_core::jellyfin::TOKEN_ENV;
use tubekeep_files::Library;
use tubekeep_jellyfin::client::{AWAY, Client};
use tubekeep_jellyfin::{PairReport, Server};
use tubekeep_store::Store;

pub const LAST: &str = "jellyfin.last";
pub const AT: &str = "jellyfin.sync_at";

static RUNNING: AtomicBool = AtomicBool::new(false);

fn token() -> Option<String> {
    std::env::var(TOKEN_ENV).ok().filter(|t| !t.trim().is_empty())
}

pub fn has_token() -> bool {
    token().is_some()
}

/// The line `serve` logs at start: none when the sync is off (no address), which is the usual case;
/// otherwise what will and will not happen, so an address without a key is not silently idle.
pub fn describe(s: &tubekeep_core::JellyfinSettings, has_token: bool) -> Option<String> {
    if s.url.is_empty() {
        return None;
    }
    if !has_token {
        return Some(format!("{} is set but {TOKEN_ENV} is not: nothing is sent to Jellyfin", s.url));
    }
    let scan = if s.scan_after_downloads { "; asks it to scan after downloads" } else { "" };
    Some(match (s.users.len(), s.every_minutes) {
        (0, _) => format!("{}: no user pairs, nothing is synced{scan}", s.url),
        (n, 0) => format!("{}: {n} user pair(s), synced only when asked{scan}", s.url),
        (n, m) => format!("{}: {n} user pair(s), synced every {m} min{scan}", s.url),
    })
}

fn client(library: &Library) -> Result<(Client, tubekeep_core::JellyfinSettings), String> {
    let s = library.load_settings().map_err(|e| e.to_string())?.jellyfin;
    if s.url.is_empty() {
        return Err("no Jellyfin address yet (Settings → Jellyfin, or `tubekeep config set jellyfin.url …`)".into());
    }
    let token = token().ok_or_else(|| format!("no Jellyfin API key: set {TOKEN_ENV} in tubekeep's environment"))?;
    Ok((Client::new(&s.url, &token), s))
}

/// One sync, start to end; the result (or the error) is also kept as the last one, unless a dry run.
pub fn run(library: &Library, db: &Path, dry_run: bool) -> Result<Value, String> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("a Jellyfin sync is already running".into());
    }
    let out = (|| {
        let store = Store::open(db).map_err(|e| format!("{}: {e}", db.display()))?;
        let now = jiff::Timestamp::from_second(jiff::Timestamp::now().as_second()).map_err(|e| e.to_string())?.to_string();
        let result = client(library).and_then(|(c, s)| {
            if !s.configured() {
                return Err("no user pairs yet (Settings → Jellyfin)".into());
            }
            tubekeep_jellyfin::sync(&c, &store, &s, dry_run, &now)
        });
        let report = match &result {
            Ok(pairs) => json!({"at": now, "dry_run": dry_run, "pairs": pairs}),
            Err(e) => json!({"at": now, "dry_run": dry_run, "error": e}),
        };
        if !dry_run {
            let before = store.meta_get(LAST).ok().flatten().and_then(|l| serde_json::from_str::<Value>(&l).ok());
            let was_away = before.is_some_and(|l| found_away(&l));
            let _ = store.meta_set(LAST, &report.to_string());
            for p in result.as_ref().map(Vec::as_slice).unwrap_or_default() {
                eprintln!(
                    "[jellyfin] {} ↔ {}: {} matched, {} into tubekeep, {} into Jellyfin{}{}",
                    p.tubekeep,
                    p.jellyfin,
                    p.matched,
                    p.to_tubekeep.len(),
                    p.to_jellyfin.len(),
                    if p.failed.is_empty() { String::new() } else { format!(", {} failed", p.failed.len()) },
                    p.error.as_ref().map(|e| format!(" — {e}")).unwrap_or_default()
                );
            }
            tell(was_away, &result);
        }
        result.map(|_| report)
    })();
    RUNNING.store(false, Ordering::SeqCst);
    out
}

const SCAN: &str = "scan request: ";

/// Did the sync that left this report find Jellyfin away, as a whole or for a pair?
fn found_away(last: &Value) -> bool {
    let away = |e: &Value| e["error"].as_str().is_some_and(|e| e.starts_with(AWAY));
    away(last) || last["pairs"].as_array().is_some_and(|p| p.iter().any(away))
}

/// The Problems page after a sync. Jellyfin away once is no problem: it restarts (an update, the server's start) and the
/// next sync makes up for it, so that is told only when the sync before found it away too. What works again is solved.
fn tell(was_away: bool, result: &Result<Vec<PairReport>, String>) {
    let report = |text: String| {
        if text.contains(AWAY) && !was_away {
            eprintln!("[jellyfin] {text}; told as a problem only if the next sync finds it away too");
        } else {
            tubekeep_core::problems::report("jellyfin", text, vec![]);
        }
    };
    let pairs = match result {
        Ok(pairs) => pairs,
        Err(e) => return report(e.clone()),
    };
    let name = |p: &PairReport| format!("{} ↔ {}: ", p.tubekeep, p.jellyfin);
    let bad: Vec<String> = pairs.iter().filter(|p| p.error.is_some() || !p.failed.is_empty()).map(name).collect();
    // A scan that was not asked for is not made up for by a sync.
    tubekeep_core::problems::solve("jellyfin", |t| !t.starts_with(SCAN) && !bad.iter().any(|b| t.starts_with(b)));
    for p in pairs {
        if let Some(e) = &p.error {
            report(format!("{}{e}", name(p)));
        } else if !p.failed.is_empty() {
            report(format!("{}{} changes failed", name(p), p.failed.len()));
        }
    }
}

/// After a download run that brought videos: asks Jellyfin to scan, on a thread of its own (a log line either way).
pub fn scan_after_downloads(library: &Library) {
    let Ok(settings) = library.load_settings() else { return };
    let s = settings.jellyfin;
    if s.url.is_empty() || !s.scan_after_downloads || token().is_none() {
        return;
    }
    let library = Library::new(&library.root);
    let spawned = std::thread::Builder::new().name("tubekeep-jellyfin-scan".into()).spawn(move || {
        let result = client(&library).and_then(|(c, s)| {
            let id = match s.library.trim() {
                "" => None,
                name => Some(c.library(name)?.ok_or_else(|| format!("Jellyfin has no library named {name:?}"))?),
            };
            c.scan(id.as_deref())
        });
        match result {
            Ok(()) => {
                eprintln!("[jellyfin] asked Jellyfin to scan for the new videos");
                tubekeep_core::problems::solve("jellyfin", |t| t.starts_with(SCAN));
            }
            Err(e) => tubekeep_core::problems::report("jellyfin", format!("{SCAN}{e}"), vec![]),
        }
    });
    if let Err(e) = spawned {
        tubekeep_core::problems::report("jellyfin", e.to_string(), vec![]);
    }
}

/// Jellyfin's user names (`tubekeep jellyfin users`, Settings).
pub fn user_names(library: &Library) -> Result<Vec<String>, String> {
    let (c, _) = client(library)?;
    Ok(c.users()?.into_iter().map(|(n, _)| n).collect())
}

/// For the scheduler: due when set up, a key is there, and `every_minutes` passed since the last start.
pub fn due(s: &tubekeep_core::JellyfinSettings, now_unix: i64, last_unix: Option<i64>) -> bool {
    s.configured() && s.every_minutes > 0 && token().is_some() && last_unix.is_none_or(|t| now_unix - t >= i64::from(s.every_minutes) * 60)
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/jellyfin", get(status)).route("/jellyfin/users", get(users)).route("/jellyfin/sync", post(sync_now))
}

/// Whether it is set up, whether a key is there (never the key), and the last result.
async fn status(State(app): State<Arc<App>>, _: Admin) -> Result<Json<Value>, ApiError> {
    let last = app.db(|s| s.meta_get(LAST)).await?;
    Ok(Json(json!({
        "token": token().is_some(),
        "token_env": TOKEN_ENV,
        "running": RUNNING.load(Ordering::SeqCst),
        "last": last.and_then(|l| serde_json::from_str::<Value>(&l).ok()),
    })))
}

/// Jellyfin's user names, to pick from.
async fn users(State(app): State<Arc<App>>, _: Admin) -> Result<Json<Value>, ApiError> {
    let app = Arc::clone(&app);
    let names = tokio::task::spawn_blocking(move || user_names(&app.library))
        .await
        .map_err(|e| ApiError::internal(format!("jellyfin task: {e}")))?
        .map_err(ApiError::bad_gateway)?;
    Ok(Json(json!({ "users": names })))
}

#[derive(Deserialize, Default)]
struct SyncIn {
    #[serde(default)]
    dry_run: bool,
}

async fn sync_now(State(app): State<Arc<App>>, _: Admin, body: Option<Json<SyncIn>>) -> Result<Json<Value>, ApiError> {
    let dry = body.map(|b| b.0.dry_run).unwrap_or(false);
    let app = Arc::clone(&app);
    tokio::task::spawn_blocking(move || run(&app.library, &app.db_path, dry))
        .await
        .map_err(|e| ApiError::internal(format!("jellyfin task: {e}")))?
        .map(Json)
        .map_err(|e| if e.contains("already running") { ApiError::conflict(e) } else { ApiError::bad_gateway(e) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tubekeep_core::{JellyfinSettings, UserPair};

    #[test]
    fn off_unless_set_up() {
        let off = JellyfinSettings::default();
        assert_eq!(describe(&off, true), None, "no address: not a word");
        assert!(!due(&off, 1_000_000, None), "no address: the scheduler never starts a sync");
        let half = JellyfinSettings { url: "http://jf:8096".into(), ..Default::default() };
        assert!(describe(&half, false).is_some_and(|l| l.contains(TOKEN_ENV)), "an address without a key says so");
        assert!(describe(&half, true).is_some_and(|l| l.contains("no user pairs")));
        assert!(!due(&half, 1_000_000, None), "no pairs: no sync");
        let on = JellyfinSettings { users: vec![UserPair { tubekeep: "a".into(), jellyfin: "a".into() }], every_minutes: 0, ..half };
        assert!(!due(&on, 1_000_000, None), "0 minutes: only when asked");
        assert!(describe(&on, true).is_some_and(|l| l.contains("only when asked")));
    }

    #[test]
    fn away_once_is_quiet_and_what_works_again_is_solved() {
        let pair = |error: Option<String>, failed: usize| PairReport {
            tubekeep: "ann".into(),
            jellyfin: "tv".into(),
            error,
            failed: vec!["x".into(); failed],
            ..Default::default()
        };
        let mine = || -> Vec<(String, bool)> {
            let all = tubekeep_core::problems::list().into_iter().filter(|p| p.source == "jellyfin");
            all.map(|p| (p.text, p.solved_at.is_some())).collect()
        };
        let away = format!("{AWAY} (/Users: HTTP 502)");
        assert!(found_away(&json!({"error": away})));
        assert!(found_away(&json!({"pairs": [{"error": null}, {"error": away}]})));
        assert!(!found_away(&json!({"pairs": [{"error": null}]})) && !found_away(&json!({"error": "Jellyfin /Users: HTTP 401"})));

        tell(false, &Err(away.clone()));
        tell(false, &Ok(vec![pair(Some(away.clone()), 0)]));
        assert!(mine().is_empty(), "away once: not a word");
        tell(true, &Err(away.clone()));
        assert_eq!(mine(), [(away.clone(), false)], "away twice");
        tell(true, &Ok(vec![pair(None, 0)]));
        assert_eq!(mine(), [(away.clone(), true)], "back");

        // Other errors are told at once, and a pair that still fails stays open.
        tell(false, &Err("Jellyfin /Users: HTTP 401".into()));
        tubekeep_core::problems::report("jellyfin", format!("{SCAN}no"), vec![]);
        tell(false, &Ok(vec![pair(None, 2)]));
        let open = || -> Vec<String> { mine().into_iter().filter(|p| !p.1).map(|p| p.0).collect() };
        assert_eq!(open(), ["ann ↔ tv: 2 changes failed", "scan request: no"]);
        tell(false, &Ok(vec![pair(None, 0)]));
        assert_eq!(open(), ["scan request: no"], "a sync does not make up for a scan");
    }
}

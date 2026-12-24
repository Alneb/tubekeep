//! When the user's cookies file is used: only when YouTube asks for a sign-in. Every other request goes out on
//! tubekeep's own short-lived session, so the account stays out of nearly all of them.

use crate::{CookieReason, SESSION_COOKIES_MAX_AGE, YtDlp, YtError, failed};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// After the bot wall was passed with cookies, they go first for this long: the wall stands on the address, so
/// asking without them again would only keep it flagged.
const WALL: Duration = Duration::from_secs(3 * 3600);

/// What needed the cookies lately (kept in memory, shared by all clones of a [`YtDlp`]).
#[derive(Debug, Clone, Default)]
pub struct SignIns(Arc<Mutex<Known>>);

#[derive(Debug, Default)]
struct Known {
    wall_until: Option<Instant>,
    /// Videos and lists YouTube showed only to the signed-in account.
    only_signed_in: HashSet<String>,
}

impl SignIns {
    fn lock(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn needed(&self, what: &str) -> bool {
        let k = self.lock();
        k.wall_until.is_some_and(|t| Instant::now() < t) || k.only_signed_in.contains(what)
    }
    fn remember(&self, what: &str, refusal: &YtError) {
        let mut k = self.lock();
        if matches!(refusal, YtError::NeedsCookies(CookieReason::BotCheck)) {
            k.wall_until = Some(Instant::now() + WALL);
        } else {
            k.only_signed_in.insert(what.to_owned());
        }
    }
}

/// Whether YouTube's refusal may end with an account: the age gate, the bot wall, members-only and private videos,
/// private playlists (which it calls missing). Never a throttle, a deletion or a network failure.
fn asks_for_sign_in(e: &YtError) -> bool {
    use tubekeep_core::Availability::{MembersOnly, Private};
    match e {
        YtError::NeedsCookies(_) | YtError::Unavailable(Private | MembersOnly) => true,
        YtError::Other(line) => {
            let l = line.to_lowercase();
            ["playlist does not exist", "playlist is private", "private playlist", "sign in", "log in", "login", "logged"]
                .iter()
                .any(|n| l.contains(n))
        }
        _ => false,
    }
}

/// Lists that belong to the account itself ("Liked videos", "Watch later"): pointless without cookies.
fn is_own_list(what: &str) -> bool {
    what.split(['?', '&']).any(|p| p == "list=LL" || p == "list=WL")
}

impl YtDlp {
    /// The user's cookies file, if there is one now.
    fn user_cookies(&self) -> Option<PathBuf> {
        self.cookies.clone().filter(|c| c.is_file())
    }

    /// tubekeep's own cookie jar (a stale one is removed first, so yt-dlp starts afresh).
    fn session_jar(&self) -> Option<PathBuf> {
        let jar = self.session_cookies.as_ref()?;
        let stale =
            std::fs::metadata(jar).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() > SESSION_COOKIES_MAX_AGE);
        if stale {
            let _ = std::fs::remove_file(jar);
        }
        if let Some(dir) = jar.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Some(jar.clone())
    }

    /// Runs one yt-dlp call about `what` (a video id or a list's address), without the user's cookies unless
    /// YouTube asks for a sign-in; then once more with them. What needed them is remembered, so the next call
    /// about it (the download after its probe) starts with them. Stale cookies are set aside on the way.
    ///
    /// `run` gets the cookie file to pass and answers with the error and yt-dlp's stderr (empty when it never
    /// ran). Only the final failure is reported as a problem, under `label`.
    pub(crate) fn signed_in_if_asked<T>(
        &self,
        label: &str,
        what: &str,
        mut run: impl FnMut(Option<&Path>) -> Result<T, (YtError, String)>,
    ) -> Result<T, YtError> {
        let report = |(e, stderr): (YtError, String)| if stderr.is_empty() { e } else { failed(label, &stderr) };
        if (is_own_list(what) || self.sign_ins.needed(what))
            && let Some(cookies) = self.user_cookies()
        {
            match run(Some(&cookies)) {
                Err((_, stderr)) if self.set_aside_rotated_cookies(&stderr) => {}
                r => return r.map_err(report),
            }
        }
        let jar = self.session_jar();
        let refused = match run(jar.as_deref()) {
            Err(refused) if asks_for_sign_in(&refused.0) => refused,
            r => return r.map_err(report),
        };
        let Some(cookies) = self.user_cookies() else { return Err(report(refused)) };
        eprintln!("[yt-dlp] {label}: {}; trying with the cookies file", refused.0);
        match run(Some(&cookies)) {
            Ok(t) => {
                self.sign_ins.remember(what, &refused.0);
                Ok(t)
            }
            Err((_, stderr)) if self.set_aside_rotated_cookies(&stderr) => Err(report(refused)),
            Err(e) => Err(report(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify;

    const AGE: &str = "ERROR: [youtube] a: Sign in to confirm your age. This video may be inappropriate for some users.";
    const BOT: &str = "ERROR: [youtube] a: Sign in to confirm you're not a bot.";
    const STALE: &str = "WARNING: [youtube] The provided YouTube account cookies are no longer valid.\nERROR: [youtube] a: Sign in to confirm you're not a bot.";

    /// A yt-dlp with a cookies file (or without) in a folder of its own.
    fn ytdlp(name: &str, cookies: bool) -> YtDlp {
        let dir = std::env::temp_dir().join(format!("tubekeep-signin-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("cookies.txt");
        if cookies {
            std::fs::write(&file, "x").expect("cookies");
        }
        YtDlp { cookies: Some(file), session_cookies: Some(dir.join("session.txt")), ..YtDlp::default() }
    }

    /// Runs one call; `out` answers without and with the account. Gives the result and which calls were signed in.
    fn call(y: &YtDlp, what: &str, without: Result<(), &str>, with: Result<(), &str>) -> (Result<(), YtError>, Vec<bool>) {
        let mut calls = Vec::new();
        let r = y.signed_in_if_asked("test", what, |c| {
            let signed = c == y.cookies.as_deref();
            calls.push(signed);
            (if signed { with } else { without }).map_err(|s| (classify(s), s.to_owned()))
        });
        (r, calls)
    }

    #[test]
    fn cookies_stay_out_of_it_until_youtube_asks() {
        let y = ytdlp("quiet", true);
        assert_eq!(call(&y, "a", Ok(()), Ok(())), (Ok(()), vec![false]));
        for other in ["ERROR: HTTP Error 429: Too Many Requests", "ERROR: [youtube] a: Video unavailable", "ERROR: timed out"] {
            assert_eq!(call(&y, "a", Err(other), Ok(())), (Err(classify(other)), vec![false]), "{other}");
        }
    }

    #[test]
    fn an_age_gate_is_remembered_for_that_video_only() {
        let y = ytdlp("age", true);
        assert_eq!(call(&y, "a", Err(AGE), Ok(())), (Ok(()), vec![false, true]));
        assert_eq!(call(&y.clone(), "a", Err(AGE), Ok(())), (Ok(()), vec![true]), "the download after the probe");
        assert_eq!(call(&y, "b", Ok(()), Ok(())), (Ok(()), vec![false]));
    }

    #[test]
    fn the_bot_wall_is_remembered_for_every_video() {
        let y = ytdlp("bot", true);
        assert_eq!(call(&y, "a", Err(BOT), Ok(())), (Ok(()), vec![false, true]));
        assert_eq!(call(&y, "b", Err(BOT), Ok(())), (Ok(()), vec![true]));
    }

    #[test]
    fn private_lists_and_the_accounts_own_lists() {
        let y = ytdlp("lists", true);
        let gone = "ERROR: [youtube:tab] PLx: YouTube said: The playlist does not exist.";
        assert_eq!(call(&y, "https://www.youtube.com/playlist?list=PLx", Err(gone), Ok(())), (Ok(()), vec![false, true]));
        assert_eq!(call(&y, "https://www.youtube.com/playlist?list=LL", Err(gone), Ok(())), (Ok(()), vec![true]));
        assert_eq!(call(&y, "https://www.youtube.com/playlist?list=LLabc", Ok(()), Ok(())), (Ok(()), vec![false]));
    }

    #[test]
    fn refused_with_cookies_too() {
        let y = ytdlp("both", true);
        assert_eq!(call(&y, "a", Err(AGE), Err(AGE)), (Err(classify(AGE)), vec![false, true]));
        assert_eq!(call(&y, "a", Err(AGE), Ok(())).1, vec![false, true], "a refusal is not remembered");
    }

    #[test]
    fn no_cookies_file_means_one_call() {
        assert_eq!(call(&ytdlp("none", false), "a", Err(AGE), Ok(())), (Err(classify(AGE)), vec![false]));
    }

    #[test]
    fn stale_cookies_are_set_aside() {
        let y = ytdlp("stale", true);
        assert_eq!(call(&y, "a", Err(AGE), Err(STALE)), (Err(classify(AGE)), vec![false, true]), "the first answer stands");
        assert!(y.user_cookies().is_none());
        let y = ytdlp("stale-first", true);
        y.sign_ins.remember("a", &classify(BOT));
        assert_eq!(call(&y, "a", Ok(()), Err(STALE)), (Ok(()), vec![true, false]), "goes on without them");
        assert!(y.user_cookies().is_none());
    }
}

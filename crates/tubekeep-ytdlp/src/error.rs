//! yt-dlp's failures, typed. The queue decides retry / give up / tell the user by `match`, never by
//! searching strings itself: the strings are matched once, here, against yt-dlp's own wording.

use std::time::Duration;
use tubekeep_core::Availability;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum YtError {
    /// YouTube no longer serves the video (private, deleted, members-only, region-blocked).
    #[error("YouTube does not serve this video: {}", .0.words())]
    Unavailable(Availability),
    /// Sign-in needed: the age gate (that video only), or the "confirm you're not a bot" wall, which YouTube puts
    /// on an address that asked too much and lifts after hours of quiet.
    #[error("{}", match .0 {
        CookieReason::AgeRestricted => "YouTube shows this video only to a signed-in account (age-restricted)",
        CookieReason::BotCheck => "YouTube asks this address to prove it is not a bot: it asked too much lately; tubekeep leaves YouTube alone for 3 hours (it clears by itself, no cookies needed)",
    })]
    NeedsCookies(CookieReason),
    /// HTTP 429 / "Too Many Requests".
    #[error("rate-limited by YouTube")]
    RateLimited,
    /// The JavaScript challenge could not be solved: the JS runtime or the solver script is missing or
    /// stale. Fix: install / update quickjs-ng and yt-dlp (+ yt-dlp-ejs).
    #[error("yt-dlp could not solve YouTube's JavaScript challenge — check the JS runtime and update yt-dlp")]
    JsChallenge,
    /// None of the requested formats exists (often a symptom of `JsChallenge`).
    #[error("the requested format is not available")]
    FormatUnavailable,
    /// DNS, TCP, TLS, timeouts: one request failed, others may well work.
    #[error("network error: {0}")]
    Network(String),
    /// This machine has no network at all (no DNS answer, no route). Every request would fail the same way,
    /// so the run stops with every item untouched (TA: "lost the internet, abort!") instead of spending each
    /// queued video's attempts in turn.
    #[error("no network: {0}")]
    Offline(String),
    /// The program could not be started.
    #[error("yt-dlp could not be run: {0}")]
    NotInstalled(String),
    /// yt-dlp ran but printed something tubekeep could not read.
    #[error("unexpected yt-dlp output: {0}")]
    BadOutput(String),
    #[error("i/o: {0}")]
    Io(String),
    /// Anything not recognised: yt-dlp's last ERROR line, verbatim.
    #[error("yt-dlp failed: {0}")]
    Other(String),
    /// A subtitle track failed (YouTube rate-limits caption files first, HTTP 429) and yt-dlp gave up on the
    /// whole video for it. The video itself is fine: download it without subtitles; a refresh adds them later.
    #[error("subtitles not fetched: {0}")]
    Subtitles(String),
    /// Stopped on request (the stop button); the partial files are kept for a resume.
    #[error("stopped")]
    Cancelled,
}

/// Why YouTube asked for a signed-in session. The two differ in reach: an age gate concerns one video,
/// the bot wall concerns every request from this address — so the queue fails the item for the first
/// and stops the whole run for the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookieReason {
    AgeRestricted,
    BotCheck,
}

impl std::fmt::Display for CookieReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CookieReason::AgeRestricted => "age-restricted",
            CookieReason::BotCheck => "bot check",
        })
    }
}

/// What the queue should do about a failure. Two questions in one type: does THIS video get another try,
/// and can the REST of the queue go on? Decided once here, by exhaustive match, so the queue never guesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// Final for this video (it is gone, private, members-only): fail the item; the queue goes on.
    Never,
    /// Transient and local to this video: try it again after this long; the queue goes on.
    After(Duration),
    /// This video needs something first (cookies for an age gate, another format): fail the item until a
    /// human presses retry; the queue goes on.
    FixVideo,
    /// The setup is broken for every video (bot wall, JS runtime, yt-dlp missing or stale): stop the run;
    /// the item stays pending, untouched, for after the fix.
    FixSetup,
    /// YouTube is throttling this address: stop the run and leave everything alone for this long.
    Backoff(Duration),
    /// Nothing can be reached from here: stop the run, the item untouched (no attempt used), and look again
    /// after this long.
    Offline(Duration),
}

impl YtError {
    pub fn retry(&self) -> Retry {
        match self {
            YtError::Unavailable(_) => Retry::Never,
            YtError::RateLimited => Retry::Backoff(Duration::from_secs(30 * 60)),
            YtError::Network(_) | YtError::Io(_) => Retry::After(Duration::from_secs(5 * 60)),
            YtError::Offline(_) => Retry::Offline(Duration::from_secs(5 * 60)),
            YtError::NeedsCookies(CookieReason::AgeRestricted) | YtError::FormatUnavailable | YtError::BadOutput(_) => Retry::FixVideo,
            // TA without cookies meets it too and waits it out; asking again sooner (every add starting a run) only
            // keeps the address flagged. Every job stops, and nothing starts before the time is up.
            YtError::NeedsCookies(CookieReason::BotCheck) => Retry::Backoff(Duration::from_secs(3 * 3600)),
            YtError::JsChallenge | YtError::NotInstalled(_) => Retry::FixSetup,
            YtError::Other(_) | YtError::Subtitles(_) => Retry::After(Duration::from_secs(60 * 60)),
            // Not a failure of the video: it simply was not finished. Pick it up on the next run.
            YtError::Cancelled => Retry::After(Duration::ZERO),
        }
    }
}

/// Reads yt-dlp's stderr and names the failure. Patterns are yt-dlp's (and YouTube's) own messages,
/// matched case-insensitively; the most specific wins, so the order below matters.
pub fn classify(stderr: &str) -> YtError {
    // Curly apostrophes (YouTube's own texts use them) are folded so `isn't` matches either way.
    let lower = stderr.to_lowercase().replace('\u{2019}', "'");
    let has = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));

    // No DNS answer or no route: the machine is offline, not the video (yt-dlp wraps it in "Unable to
    // download webpage", so this is checked before the per-request network errors below).
    if has(&[
        "temporary failure in name resolution",
        "name or service not known",
        "network is unreachable",
        "no address associated with hostname",
        "nodename nor servname",
    ]) {
        return YtError::Offline(last_error_line(stderr));
    }
    // yt-dlp writes the subtitle files before the video and stops at the first that fails ("ERROR: Unable to
    // download video subtitles for 'it': HTTP Error 429"): the video is not at fault, so this comes before the
    // rate-limit check, which would stop the whole run.
    if lower.lines().any(|l| l.trim_start().starts_with("error:") && l.contains("unable to download video subtitles")) {
        return YtError::Subtitles(last_error_line(stderr));
    }
    if has(&["private video"]) {
        return YtError::Unavailable(Availability::Private);
    }
    if has(&["members-only", "join this channel", "available to this channel's members"]) {
        return YtError::Unavailable(Availability::MembersOnly);
    }
    if has(&["not available in your country", "blocked it in your country", "geo restriction"]) {
        return YtError::Unavailable(Availability::RegionBlocked);
    }
    // YouTube's session-level throttle wears the words "Video unavailable" too ("This content isn't
    // available, try again later"): it must be read as a rate limit BEFORE the deleted check, or a throttled
    // refresh would mark healthy videos as gone (TA's reindex has exactly this failure mode).
    if has(&["content isn't available", "content is not available", "try again later"]) {
        return YtError::RateLimited;
    }
    // "Video unavailable" (the page) and "This video is unavailable" (an id that never existed, or a removed one)
    // are both deletions; a deletion is believed only after a second look (Suspect), so a wording slip is cheap.
    if has(&[
        "has been removed",
        "video unavailable",
        "video is unavailable",
        "no longer available",
        "account associated with this video has been terminated",
    ]) {
        return YtError::Unavailable(Availability::Deleted);
    }
    // The sign-in walls count only when yt-dlp gave up on them (an ERROR line). One client of several meeting
    // the bot wall is a WARNING while another client carries on; read as the cause, it would stop the whole
    // runner over a failure that was really something else (a 403, a timeout).
    let errors: String = lower.lines().filter(|l| l.trim_start().starts_with("error:")).collect::<Vec<_>>().join("\n");
    let error_has = |needles: &[&str]| needles.iter().any(|n| errors.contains(n));
    if error_has(&["confirm your age", "inappropriate for some users"]) {
        return YtError::NeedsCookies(CookieReason::AgeRestricted);
    }
    if error_has(&["not a bot", "sign in to confirm"]) {
        return YtError::NeedsCookies(CookieReason::BotCheck);
    }
    if has(&["http error 429", "too many requests"]) {
        return YtError::RateLimited;
    }
    if has(&["requested format is not available"]) {
        // With a failed challenge in the same run, the challenge is the cause.
        return if has(&["challenge solving failed"]) { YtError::JsChallenge } else { YtError::FormatUnavailable };
    }
    if has(&["challenge solving failed", "no supported javascript runtime"]) {
        return YtError::JsChallenge;
    }
    if has(&["timed out", "connection reset", "unable to download webpage", "ssl:"]) {
        return YtError::Network(last_error_line(stderr));
    }
    YtError::Other(last_error_line(stderr))
}

/// The last `ERROR:` line, else the last non-empty line.
fn last_error_line(stderr: &str) -> String {
    let lines = || stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    lines().rev().find(|l| l.starts_with("ERROR:")).or_else(|| lines().next_back()).unwrap_or("(no output)").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_real_messages() {
        let cases: &[(&str, YtError)] = &[
            ("ERROR: [youtube] abc: Private video. Sign in if you've been granted access", YtError::Unavailable(Availability::Private)),
            (
                "ERROR: [youtube] abc: Video unavailable. This video has been removed by the uploader",
                YtError::Unavailable(Availability::Deleted),
            ),
            (
                "ERROR: [youtube] abc: Join this channel to get access to members-only content",
                YtError::Unavailable(Availability::MembersOnly),
            ),
            (
                "ERROR: [youtube] abc: Sign in to confirm your age. This video may be inappropriate",
                YtError::NeedsCookies(CookieReason::AgeRestricted),
            ),
            ("ERROR: [youtube] abc: Sign in to confirm you’re not a bot.", YtError::NeedsCookies(CookieReason::BotCheck)),
            ("ERROR: unable to download video data: HTTP Error 429: Too Many Requests", YtError::RateLimited),
            (
                "WARNING: [youtube] kL9BTbIGxLg: Some formats may be missing\nERROR: Unable to download video subtitles for 'it': HTTP Error 429: Too Many Requests",
                YtError::Subtitles("ERROR: Unable to download video subtitles for 'it': HTTP Error 429: Too Many Requests".into()),
            ),
            ("ERROR: [youtube] abc: Video unavailable. This content isn't available, try again later.", YtError::RateLimited),
            ("ERROR: [youtube] abc: Video unavailable. This content isn’t available.", YtError::RateLimited),
            ("ERROR: [youtube] abc: Video unavailable", YtError::Unavailable(Availability::Deleted)),
            (
                "WARNING: [youtube] abc: n challenge solving failed: Some formats may be missing\nERROR: [youtube] abc: Requested format is not available",
                YtError::JsChallenge,
            ),
            ("ERROR: [youtube] abc: Requested format is not available. Use --list-formats", YtError::FormatUnavailable),
            // A real run without a JS runtime on an id that never existed: the warning is not the cause.
            (
                "WARNING: [youtube] No supported JavaScript runtime could be found. Only deno is enabled by default\n\
                 ERROR: [youtube] jNQXAC9IVRx: This video is unavailable",
                YtError::Unavailable(Availability::Deleted),
            ),
        ];
        for (text, want) in cases {
            assert_eq!(&classify(text), want, "{text}");
        }
        assert!(matches!(classify("ERROR: [youtube] abc: Unable to download webpage: timed out"), YtError::Network(_)));
        assert!(matches!(
            classify(
                "ERROR: [youtube] abc: Unable to download webpage: <urlopen error [Errno -3] Temporary failure in name resolution> (caused by TransportError)"
            ),
            YtError::Offline(_)
        ));
        assert_eq!(classify("WARNING: x\nERROR: something new\n"), YtError::Other("ERROR: something new".into()));
        // One client met the bot wall (a warning), another went on, and the download died of something else:
        // not a bot check, the runner must not stop for it.
        let mixed = "WARNING: [youtube] abc: tv_samsung client: Sign in to confirm you’re not a bot\n\
                     ERROR: unable to download video data: HTTP Error 403: Forbidden";
        assert_eq!(classify(mixed), YtError::Other("ERROR: unable to download video data: HTTP Error 403: Forbidden".into()));
    }

    #[test]
    fn retry_policy() {
        assert_eq!(YtError::Unavailable(Availability::Deleted).retry(), Retry::Never);
        assert_eq!(YtError::JsChallenge.retry(), Retry::FixSetup);
        assert_eq!(YtError::NeedsCookies(CookieReason::BotCheck).retry(), Retry::Backoff(Duration::from_secs(3 * 3600)), "waited out");
        assert_eq!(YtError::NeedsCookies(CookieReason::AgeRestricted).retry(), Retry::FixVideo);
        assert!(matches!(YtError::RateLimited.retry(), Retry::Backoff(_)));
        assert!(matches!(YtError::Network("x".into()).retry(), Retry::After(_)));
        assert!(matches!(YtError::Offline("x".into()).retry(), Retry::Offline(_)));
    }
}

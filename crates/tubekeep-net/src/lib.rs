//! Small HTTP clients for the two community APIs tubekeep uses. Each has a pure `parse_*` function (tested on
//! recorded responses) and a thin `fetch_*` around it, so the network never hides inside the logic.
//!
//! - **SponsorBlock** through its privacy API: only the first 4 hex digits of `sha256(video id)` are sent, and
//!   the video's own entry is picked out of the answer — the server never learns which video is watched.
//! - **Return YouTube Dislike**: dislike count and rating, which YouTube no longer publishes.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tubekeep_core::YtVideoId;
use tubekeep_core::watch::SbCategory;

const SB_API: &str = "https://sponsor.ajay.app/api";
const RYD_API: &str = "https://returnyoutubedislikeapi.com";
const USER_AGENT: &str = concat!("tubekeep/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("{service}: {message}")]
    Http { service: &'static str, message: String },
    /// The server answered with this status (not 200, not 404).
    #[error("{service}: HTTP {code}")]
    Status { service: &'static str, code: u16 },
    #[error("{service}: unexpected answer: {message}")]
    Parse { service: &'static str, message: String },
}

/// One SponsorBlock segment, as stored in `<stem>.sponsorblock.json` and sent to the player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub uuid: String,
    pub category: SbCategory,
    pub start_s: f64,
    pub end_s: f64,
    /// `poi_highlight` is a single point (start == end); everything else is a range.
    pub votes: i64,
    pub locked: bool,
}

/// The first 4 hex characters of `sha256(video id)` — what the privacy API is asked for.
pub fn sb_hash_prefix(id: &YtVideoId) -> String {
    let digest = Sha256::digest(id.as_str().as_bytes());
    digest.iter().take(2).map(|b| format!("{b:02x}")).collect()
}

/// Picks `id`'s segments out of a hash-prefix answer (`[{videoID, segments: [...]}, …]`). Categories tubekeep
/// does not know are dropped (SponsorBlock adds some now and then); malformed entries are an error, not silence.
pub fn parse_sponsorblock(id: &YtVideoId, body: &str) -> Result<Vec<Segment>, NetError> {
    let err = |m: String| NetError::Parse { service: "SponsorBlock", message: m };
    let all: Vec<Value> = serde_json::from_str(body).map_err(|e| err(e.to_string()))?;
    let Some(mine) = all.iter().find(|v| v.get("videoID").and_then(Value::as_str) == Some(id.as_str())) else {
        return Ok(Vec::new());
    };
    let raw = mine.get("segments").and_then(Value::as_array).ok_or_else(|| err("no `segments` array".into()))?;
    let mut out = Vec::new();
    for s in raw {
        let Some(category) = s.get("category").and_then(Value::as_str).and_then(SbCategory::from_api) else { continue };
        let range = s.get("segment").and_then(Value::as_array).ok_or_else(|| err("segment without a range".into()))?;
        let (Some(start_s), Some(end_s)) = (range.first().and_then(Value::as_f64), range.get(1).and_then(Value::as_f64)) else {
            return Err(err("segment range is not two numbers".into()));
        };
        out.push(Segment {
            uuid: s.get("UUID").and_then(Value::as_str).unwrap_or("").to_owned(),
            category,
            start_s,
            end_s: end_s.max(start_s),
            votes: s.get("votes").and_then(Value::as_i64).unwrap_or(0),
            locked: s.get("locked").and_then(Value::as_i64).unwrap_or(0) != 0,
        });
    }
    out.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    Ok(out)
}

/// Fetches all categories' segments for `id`. "No segments" (HTTP 404) is an empty list, not an error.
pub fn fetch_sponsorblock(id: &YtVideoId) -> Result<Vec<Segment>, NetError> {
    // `categories=["sponsor",…]`, percent-encoded: `[` `]` `"` are not valid raw in a URL query.
    let cats: Vec<String> = SbCategory::ALL.iter().map(|c| format!("%22{}%22", c.api_name())).collect();
    let url = format!("{SB_API}/skipSegments/{}?categories=%5B{}%5D", sb_hash_prefix(id), cats.join(","));
    match get(&url, "SponsorBlock")? {
        None => Ok(Vec::new()),
        Some(body) => parse_sponsorblock(id, &body),
    }
}

/// Dislikes and rating from Return YouTube Dislike.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Votes {
    pub likes: u64,
    pub dislikes: u64,
    /// 1–5 stars, as the API computes it.
    pub rating: f64,
}

pub fn parse_ryd(body: &str) -> Result<Votes, NetError> {
    let v: Value = serde_json::from_str(body).map_err(|e| NetError::Parse { service: "RYD", message: e.to_string() })?;
    let n = |k: &str| v.get(k).and_then(Value::as_u64);
    Ok(Votes {
        likes: n("likes").unwrap_or(0),
        dislikes: n("dislikes").ok_or_else(|| NetError::Parse { service: "RYD", message: "no `dislikes`".into() })?,
        rating: v.get("rating").and_then(Value::as_f64).unwrap_or(0.0),
    })
}

pub fn fetch_ryd(id: &YtVideoId) -> Result<Option<Votes>, NetError> {
    match get(&format!("{RYD_API}/votes?videoId={id}"), "RYD")? {
        None => Ok(None),
        Some(body) => parse_ryd(&body).map(Some),
    }
}

/// Title and channel name from YouTube's oEmbed endpoint: one small public request, outside the player and its
/// bot check, so a video added to the queue has a name before its probe. `Ok(None)`: YouTube has no such video
/// (or it is private).
pub fn fetch_oembed(id: &YtVideoId) -> Result<Option<(String, String)>, NetError> {
    let url = format!("https://www.youtube.com/oembed?format=json&url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3D{id}");
    match get(&url, "oEmbed")? {
        None => Ok(None),
        Some(body) => parse_oembed(&body).map(Some),
    }
}

pub fn parse_oembed(body: &str) -> Result<(String, String), NetError> {
    let v: Value = serde_json::from_str(body).map_err(|e| NetError::Parse { service: "oEmbed", message: e.to_string() })?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let title = s("title");
    if title.is_empty() {
        return Err(NetError::Parse { service: "oEmbed", message: "no `title`".into() });
    }
    Ok((title, s("author_name")))
}

/// Downloads a thumbnail (from YouTube's image CDN). Like TA: up to three tries with a growing pause
/// (1 s, 2 s) on network errors; a 404 is an answer (`Ok(None)`: the video has no such image), not retried.
pub fn fetch_thumbnail(url: &str) -> Result<Option<Vec<u8>>, NetError> {
    const MAX: usize = 10 * 1024 * 1024;
    let mut last = None;
    for attempt in 0..3_u64 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(attempt));
        }
        match fetch(url, "thumbnail", |r| r.with_config().limit(MAX as u64).read_to_vec()) {
            Ok(x) => return Ok(x),
            // An HTTP status other than 404 is the server's answer; retrying it would only add load.
            Err(e @ (NetError::Status { .. } | NetError::Parse { .. })) => return Err(e),
            Err(e @ NetError::Http { .. }) => last = Some(e),
        }
    }
    Err(last.unwrap_or(NetError::Http { service: "thumbnail", message: "no attempt made".into() }))
}

/// GET with a timeout and our user agent; `Ok(None)` for 404.
fn get(url: &str, service: &'static str) -> Result<Option<String>, NetError> {
    fetch(url, service, |r| r.read_to_string())
}

fn fetch<T>(url: &str, service: &'static str, read: impl FnOnce(&mut ureq::Body) -> Result<T, ureq::Error>) -> Result<Option<T>, NetError> {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).http_status_as_error(false).user_agent(USER_AGENT).build().into();
    let mut resp = agent.get(url).call().map_err(|e| NetError::Http { service, message: e.to_string() })?;
    match resp.status().as_u16() {
        200 => read(resp.body_mut()).map(Some).map_err(|e| NetError::Http { service, message: e.to_string() }),
        404 => Ok(None),
        code => Err(NetError::Status { service, code }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oembed_gives_title_and_channel() {
        let body = r#"{"title":"Me at the zoo","author_name":"jawed","author_url":"https://www.youtube.com/@jawed","type":"video"}"#;
        assert_eq!(parse_oembed(body).expect("ok"), ("Me at the zoo".to_owned(), "jawed".to_owned()));
        assert!(parse_oembed("{}").is_err());
    }

    fn id() -> YtVideoId {
        "dQw4w9WgXcQ".parse().expect("id")
    }

    #[test]
    fn hash_prefix_is_sha256() {
        // Computed independently: `printf %s dQw4w9WgXcQ | sha256sum` → 5f6b…
        assert_eq!(sb_hash_prefix(&id()), "5f6b");
    }

    #[test]
    fn picks_own_video_out_of_the_prefix_answer() {
        let body = r#"[
          {"videoID":"other_video","segments":[{"category":"sponsor","segment":[1,2],"UUID":"x"}]},
          {"videoID":"dQw4w9WgXcQ","segments":[
            {"category":"intro","segment":[0.0,5.2],"UUID":"b","votes":3,"locked":0},
            {"category":"sponsor","segment":[61.5,90.25],"UUID":"a","votes":12,"locked":1},
            {"category":"chapter","segment":[100,110],"UUID":"c"},
            {"category":"poi_highlight","segment":[200,200],"UUID":"d"}
          ]}]"#;
        let s = parse_sponsorblock(&id(), body).expect("parse");
        assert_eq!(s.len(), 3, "unknown category dropped");
        assert_eq!(s[0].category, SbCategory::Intro);
        assert_eq!((s[1].start_s, s[1].end_s, s[1].locked, s[1].votes), (61.5, 90.25, true, 12));
        assert_eq!(s[2].start_s, s[2].end_s, "a highlight is a point");
        assert!(parse_sponsorblock(&id(), r#"[{"videoID":"zzz","segments":[]}]"#).expect("ok").is_empty());
        assert!(parse_sponsorblock(&id(), r#"[{"videoID":"dQw4w9WgXcQ","segments":[{"category":"sponsor","segment":["a"]}]}]"#).is_err());
    }

    #[test]
    fn ryd() {
        let v = parse_ryd(r#"{"id":"dQw4w9WgXcQ","likes":18000000,"dislikes":450000,"rating":4.92,"viewCount":1}"#).expect("ok");
        assert_eq!((v.likes, v.dislikes), (18_000_000, 450_000));
        assert!(parse_ryd(r#"{"likes":1}"#).is_err());
    }
}

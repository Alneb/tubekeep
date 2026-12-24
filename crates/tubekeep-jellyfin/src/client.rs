//! Jellyfin's HTTP API (10.9 and later: `/Items?userId=`, `/UserItems/{id}/UserData`), signed in with an API
//! key from the dashboard (`Authorization: MediaBrowser Token="…"`). The key is never printed.

use crate::{Item, Server};
use serde_json::{Value, json};
use std::time::Duration;
use tubekeep_store::SyncState;

/// Jellyfin counts time in ticks of 100 ns.
const TICKS_PER_S: f64 = 10_000_000.0;
const PAGE: usize = 1000;
const KINDS: &str = "Episode,Movie,Video,MusicVideo,Audio";

/// How every error starts that says Jellyfin itself was away (restarting, starting, no network), and nothing is wrong
/// with the settings or the request.
pub const AWAY: &str = "Jellyfin is not answering";

fn no_answer(what: &str, why: impl std::fmt::Display) -> String {
    format!("{AWAY} ({what}: {why})")
}

/// An answer that is not a success. 502 to 504 come from a proxy in front of Jellyfin, or from Jellyfin while it starts.
fn refused(what: &str, status: u16) -> String {
    match status {
        502..=504 => no_answer(what, format!("HTTP {status}")),
        _ => format!("Jellyfin {what}: HTTP {status}{}", hint(status)),
    }
}

pub struct Client {
    base: String,
    token: String,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(url: &str, token: &str) -> Client {
        let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).http_status_as_error(false).build().into();
        Client { base: url.trim_end_matches('/').to_owned(), token: token.to_owned(), agent }
    }

    fn auth(&self) -> String {
        format!(
            "MediaBrowser Client=\"tubekeep\", Device=\"tubekeep\", DeviceId=\"tubekeep\", Version=\"{}\", Token=\"{}\"",
            env!("CARGO_PKG_VERSION"),
            self.token
        )
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        let what = path.split('?').next().unwrap_or(path);
        let mut r =
            self.agent.get(&format!("{}{path}", self.base)).header("Authorization", &self.auth()).call().map_err(|e| no_answer(what, e))?;
        let status = r.status().as_u16();
        if status != 200 {
            return Err(refused(what, status));
        }
        r.body_mut().with_config().limit(1 << 28).read_json().map_err(|e| format!("Jellyfin {what}: unreadable answer: {e}"))
    }
}

fn hint(status: u16) -> &'static str {
    match status {
        401 | 403 => " (is the API key right? Dashboard → API Keys)",
        404 => " (is this Jellyfin 10.9 or later, and the address right?)",
        _ => "",
    }
}

/// One page of `/Items`: the items and the total count.
pub fn parse_items(v: &Value) -> (Vec<Item>, usize) {
    let total = v.get("TotalRecordCount").and_then(Value::as_u64).unwrap_or(0) as usize;
    let items = v
        .get("Items")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    let ud = i.get("UserData");
                    Some(Item {
                        id: i.get("Id")?.as_str()?.to_owned(),
                        path: i.get("Path").and_then(Value::as_str).unwrap_or("").to_owned(),
                        state: SyncState {
                            watched: ud.and_then(|u| u.get("Played")).and_then(Value::as_bool).unwrap_or(false),
                            position_s: ud.and_then(|u| u.get("PlaybackPositionTicks")).and_then(Value::as_i64).unwrap_or(0) as f64
                                / TICKS_PER_S,
                        },
                        last_played: ud
                            .and_then(|u| u.get("LastPlayedDate"))
                            .and_then(Value::as_str)
                            .and_then(|s| s.parse::<jiff::Timestamp>().ok())
                            .map(|t| t.as_second()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (items, total)
}

impl Client {
    /// Asks Jellyfin to look for new and changed files: in one library (its id), or in all of them.
    pub fn scan(&self, library: Option<&str>) -> Result<(), String> {
        let path = match library {
            Some(id) => format!("/Items/{}/Refresh?Recursive=true&MetadataRefreshMode=Default&ImageRefreshMode=Default", enc(id)),
            None => "/Library/Refresh".to_owned(),
        };
        let r = self
            .agent
            .post(&format!("{}{path}", self.base))
            .header("Authorization", &self.auth())
            .send_empty()
            .map_err(|e| no_answer("scan", e))?;
        match r.status().as_u16() {
            200 | 204 => Ok(()),
            status => Err(refused("scan", status)),
        }
    }
}

impl Server for Client {
    fn users(&self) -> Result<Vec<(String, String)>, String> {
        let v = self.get("/Users")?;
        Ok(v.as_array()
            .map(|a| a.iter().filter_map(|u| Some((u.get("Name")?.as_str()?.to_owned(), u.get("Id")?.as_str()?.to_owned()))).collect())
            .unwrap_or_default())
    }

    fn library(&self, name: &str) -> Result<Option<String>, String> {
        let v = self.get("/Library/VirtualFolders")?;
        Ok(v.as_array().and_then(|a| {
            a.iter()
                .find(|f| f.get("Name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(name)))
                .and_then(|f| f.get("ItemId")?.as_str().map(str::to_owned))
        }))
    }

    fn items(&self, user_id: &str, library: Option<&str>) -> Result<Vec<Item>, String> {
        let parent = library.map(|l| format!("&ParentId={}", enc(l))).unwrap_or_default();
        let mut out = Vec::new();
        loop {
            let v = self.get(&format!(
                "/Items?userId={}&Recursive=true&IncludeItemTypes={KINDS}&Fields=Path&EnableImages=false&EnableUserData=true&StartIndex={}&Limit={PAGE}{parent}",
                enc(user_id),
                out.len()
            ))?;
            let (page, total) = parse_items(&v);
            let got = page.len();
            out.extend(page);
            if got == 0 || out.len() >= total {
                return Ok(out);
            }
        }
    }

    fn set(&self, user_id: &str, item_id: &str, s: SyncState, last_played: Option<&str>) -> Result<(), String> {
        let mut body = json!({
            "Played": s.watched,
            "PlaybackPositionTicks": if s.watched { 0 } else { (s.position_s * TICKS_PER_S) as i64 },
        });
        if let Some(at) = last_played {
            body["LastPlayedDate"] = json!(at);
        }
        let url = format!("{}/UserItems/{}/UserData?userId={}", self.base, enc(item_id), enc(user_id));
        let r =
            self.agent.post(&url).header("Authorization", &self.auth()).send_json(&body).map_err(|e| format!("Jellyfin UserData: {e}"))?;
        match r.status().as_u16() {
            200 | 204 => Ok(()),
            status => Err(format!("Jellyfin UserData: HTTP {status}{}", hint(status))),
        }
    }
}

/// Ids are hex; anything else is percent-encoded rather than trusted.
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'-' { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

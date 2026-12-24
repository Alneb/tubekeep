//! Flat listings: a channel tab or a playlist as a list of video ids, without opening each video
//! (`yt-dlp -J --flat-playlist`; TA's `extract_flat` with `playlist_items`). One request per page of entries,
//! where opening every video would cost one per video. The runner opens each video anyway when it downloads it.

use crate::{YtDlp, YtError};
use serde_json::Value;
use tubekeep_core::{YtChannelId, YtVideoId};

/// What a flat listing said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    /// The playlist's title, or the channel tab's (`jawed - Videos`).
    pub title: String,
    pub channel_id: Option<YtChannelId>,
    /// The channel's display name.
    pub channel: Option<String>,
    /// `@handle`, without the `@`.
    pub handle: Option<String>,
    /// Newest first for a channel tab; the playlist's own order for a playlist.
    pub entries: Vec<Listed>,
    /// A channel tab's pictures at full size (yt-dlp's `avatar_uncropped` / `banner_uncropped` thumbnails).
    pub avatar_url: Option<String>,
    pub banner_url: Option<String>,
    /// The channel's or the playlist's description.
    pub description: Option<String>,
}

/// One entry of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: YtVideoId,
    pub title: String,
    /// Upcoming or live right now: nothing final to download yet (the next scan sees it again).
    pub not_yet: bool,
    /// YouTube's placeholder for a private or deleted entry of a playlist: nothing to download.
    pub unavailable: bool,
}

impl Listing {
    /// Reads `yt-dlp -J --flat-playlist` output. Entries that are not videos (a channel's nested tabs) are left out.
    pub fn from_json(v: &Value) -> Listing {
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let entries = v
            .get("entries")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        let id: YtVideoId = e.get("id")?.as_str()?.parse().ok()?;
                        let title = s(e, "title").unwrap_or_default();
                        let live = s(e, "live_status");
                        let availability = s(e, "availability");
                        Some(Listed {
                            id,
                            not_yet: matches!(live.as_deref(), Some("is_upcoming" | "is_live" | "post_live")),
                            unavailable: matches!(title.as_str(), "[Private video]" | "[Deleted video]")
                                || matches!(availability.as_deref(), Some("private" | "subscriber_only" | "premium_only")),
                            title,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let picture = |id: &str| {
            v.get("thumbnails")?
                .as_array()?
                .iter()
                .find(|t| t.get("id").and_then(Value::as_str) == Some(id))?
                .get("url")?
                .as_str()
                .map(str::to_owned)
        };
        Listing {
            avatar_url: picture("avatar_uncropped"),
            banner_url: picture("banner_uncropped"),
            description: s(v, "description").filter(|d| !d.is_empty()),
            title: s(v, "title").unwrap_or_default(),
            channel_id: s(v, "channel_id").and_then(|c| c.parse().ok()),
            channel: s(v, "channel").or_else(|| s(v, "uploader")),
            handle: s(v, "uploader_id").and_then(|h| h.strip_prefix('@').map(str::to_owned)),
            entries,
        }
    }
}

impl YtDlp {
    /// Lists a channel tab or a playlist URL, the first `cap` entries (`None`: all of them). A channel without
    /// that tab is an empty listing, not an error (TA: "This channel does not have a … tab" → nothing).
    pub fn list(&self, url: &str, cap: Option<u32>) -> Result<Listing, YtError> {
        if cap == Some(0) {
            return Ok(Listing::default());
        }
        match self.list_once(url, cap) {
            Err((_, stderr)) if self.set_aside_rotated_cookies(&stderr) => self.list_once(url, cap).map_err(|(e, _)| e),
            r => r.map_err(|(e, _)| e),
        }
    }

    fn list_once(&self, url: &str, cap: Option<u32>) -> Result<Listing, (YtError, String)> {
        let mut args: Vec<String> = vec!["-J".into(), "--flat-playlist".into()];
        if let Some(n) = cap {
            args.extend(["--playlist-items".into(), format!("1:{n}")]);
        }
        if let Some(ck) = self.cookie_file() {
            args.extend(["--cookies".into(), ck.display().to_string()]);
        }
        args.push(url.to_owned());
        let out = self
            .command_with(args)
            .output()
            .map_err(|e| (YtError::NotInstalled(format!("{}: {e}", self.program.display())), String::new()))?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            if stderr.contains("does not have a") && stderr.contains(" tab") {
                return Ok(Listing::default());
            }
            return Err((crate::failed(&format!("list {url}"), &stderr), stderr.into_owned()));
        }
        let json: Value = serde_json::from_slice(&out.stdout)
            .map_err(|e| (YtError::BadOutput(format!("yt-dlp --flat-playlist did not print JSON: {e}")), String::new()))?;
        Ok(Listing::from_json(&json))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_flat_channel_tab() {
        // Shapes as yt-dlp 2026.10 printed them (jawed/videos, 3Blue1Brown/streams, a playlist).
        let l = Listing::from_json(&json!({
            "_type": "playlist", "id": "UC4QobU6STFB0P71PMvOGN5A", "title": "jawed - Videos", "channel": "jawed",
            "channel_id": "UC4QobU6STFB0P71PMvOGN5A", "uploader_id": "@jawed",
            "thumbnails": [
                {"id": "banner_uncropped", "url": "https://yt3.googleusercontent.com/b=s0", "preference": -5},
                {"id": "avatar_uncropped", "url": "https://yt3.googleusercontent.com/a=s0", "preference": 1}
            ],
            "entries": [
                {"_type": "url", "id": "jNQXAC9IVRw", "title": "Me at the zoo", "live_status": null, "duration": 19},
                {"_type": "url", "id": "QvuQH4_05LI", "title": "Lecture", "live_status": "was_live"},
                {"_type": "url", "id": "aaaaaaaaaaa", "title": "Soon", "live_status": "is_upcoming"},
                {"_type": "url", "id": "bbbbbbbbbbb", "title": "[Private video]"},
                {"_type": "url", "id": "UCYO_jab_esuFRV4b17AJtAw", "title": "a nested tab, not a video"}
            ]
        }));
        assert_eq!(l.channel_id.as_ref().map(|c| c.as_str()), Some("UC4QobU6STFB0P71PMvOGN5A"));
        assert_eq!((l.channel.as_deref(), l.handle.as_deref()), (Some("jawed"), Some("jawed")));
        assert_eq!(
            (l.avatar_url.as_deref(), l.banner_url.as_deref()),
            (Some("https://yt3.googleusercontent.com/a=s0"), Some("https://yt3.googleusercontent.com/b=s0"))
        );
        assert_eq!(l.entries.len(), 4, "the channel id is not a video");
        assert!(!l.entries[0].not_yet && !l.entries[1].not_yet, "a past stream is a video like any other");
        assert!(l.entries[2].not_yet);
        assert!(l.entries[3].unavailable);
    }
}

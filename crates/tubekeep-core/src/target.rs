//! "What did the user point at?" — one parser for every URL shape YouTube uses, so the CLI, the
//! extension endpoint and the share target can never disagree about what a link means.
//!
//! Shape-based (no hardcoded host list beyond YouTube's own domains): the id is taken from the place
//! YouTube puts it, then validated by the newtype.

use crate::{IdError, PlaylistId, YtChannelId, YtVideoId};

/// The thing a URL names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Video(YtVideoId),
    Channel(YtChannelId),
    /// `@handle` — resolved to a [`YtChannelId`] by yt-dlp later; kept as written (without the `@`).
    Handle(String),
    Playlist(PlaylistId),
}

/// Parses a bare id or any YouTube URL: `watch?v=`, `youtu.be/`, `/shorts/`, `/live/`, `/embed/`, `/v/`,
/// `m.`/`music.`/`www.` hosts, `/channel/UC…`, `/@handle`, `playlist?list=`.
///
/// A `watch` URL that also carries `list=` is the VIDEO: the user clicked a video inside a playlist;
/// asking for the whole playlist is the explicit `playlist?list=` form.
pub fn parse_target(input: &str) -> Result<Target, IdError> {
    let s = input.trim();
    let err = || IdError::Url(s.to_owned());

    // Bare ids first: a video id, a channel id, a playlist id, a handle.
    if let Ok(v) = s.parse::<YtVideoId>() {
        return Ok(Target::Video(v));
    }
    if let Ok(c) = s.parse::<YtChannelId>() {
        return Ok(Target::Channel(c));
    }
    if let Some(h) = s.strip_prefix('@') {
        return handle(h).ok_or_else(err);
    }

    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let (host, path_query) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let (path, query) = path_query.split_once('?').unwrap_or((path_query, ""));
    let path = path.split('#').next().unwrap_or("");
    let param = |name: &str| query.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.to_owned());

    let youtube = host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com");
    if host == "youtu.be" {
        let id = path.split('/').next().unwrap_or("");
        return id.parse().map(Target::Video).map_err(|_| err());
    }
    if !youtube {
        return Err(err());
    }

    let mut segs = path.split('/').filter(|p| !p.is_empty());
    match (segs.next(), segs.next()) {
        (Some("watch"), _) => param("v").and_then(|v| v.parse().ok()).map(Target::Video).ok_or_else(err),
        (Some("shorts" | "live" | "embed" | "v" | "e"), Some(id)) => id.parse().map(Target::Video).map_err(|_| err()),
        (Some("playlist"), _) => param("list").and_then(|l| l.parse().ok()).map(Target::Playlist).ok_or_else(err),
        (Some("channel"), Some(id)) => id.parse().map(Target::Channel).map_err(|_| err()),
        (Some(seg), _) if seg.starts_with('@') => handle(&seg[1..]).ok_or_else(err),
        _ => Err(err()),
    }
}

/// A handle: 3–100 characters, letters/digits/`._-` (YouTube's own rule, ASCII-folded; non-ASCII
/// handles exist, so any alphanumeric Unicode character is accepted too).
fn handle(h: &str) -> Option<Target> {
    let ok = (3..=100).contains(&h.chars().count()) && h.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'));
    ok.then(|| Target::Handle(h.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(s: &str) -> Target {
        Target::Video(s.parse().expect("test id"))
    }

    #[test]
    fn video_shapes() {
        let v = video("dQw4w9WgXcQ");
        for url in [
            "dQw4w9WgXcQ",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/watch?feature=share&v=dQw4w9WgXcQ&t=42",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=abc",
            "https://youtu.be/dQw4w9WgXcQ?si=tracking",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/live/dQw4w9WgXcQ?feature=shared",
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
            "youtube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb",
        ] {
            assert_eq!(parse_target(url), Ok(v.clone()), "{url}");
        }
    }

    #[test]
    fn channels_handles_playlists() {
        assert_eq!(
            parse_target("https://www.youtube.com/channel/UCuAXFkgsw1L7xaCfnd5JJOw/videos"),
            Ok(Target::Channel("UCuAXFkgsw1L7xaCfnd5JJOw".parse().expect("id")))
        );
        assert_eq!(parse_target("https://www.youtube.com/@veritasium/videos"), Ok(Target::Handle("veritasium".into())));
        assert_eq!(parse_target("@3blue1brown"), Ok(Target::Handle("3blue1brown".into())));
        assert_eq!(
            parse_target("https://www.youtube.com/playlist?list=PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb"),
            Ok(Target::Playlist("PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb".parse().expect("id")))
        );
    }

    #[test]
    fn refuses_other_sites_and_junk() {
        for bad in [
            "https://vimeo.com/watch?v=dQw4w9WgXcQ",
            "https://evil.example/youtube.com/watch?v=dQw4w9WgXcQ",
            "https://notyoutube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/feed/subscriptions",
            "",
        ] {
            assert!(parse_target(bad).is_err(), "{bad}");
        }
    }
}

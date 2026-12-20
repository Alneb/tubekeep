//! What the public pages under `/s/` may show (docs/SHARING.md). Nothing is public unless the settings say so: the
//! switch, then an explicit allow list (videos, channels, playlists) or a share link, and the deny list wins over
//! both. Pure, so every rule is tested here; the server only asks [`SharingSettings::allows`].

use crate::{ChannelId, VideoId};
use serde::{Deserialize, Serialize};

/// What an allow or deny line, or a share link, names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ShareTarget {
    Video(VideoId),
    Channel(ChannelId),
    /// A YouTube playlist (`PL…`, `UU…`, `OL…`) or one of tubekeep's own (`tk-…`).
    Playlist(String),
}

impl ShareTarget {
    /// A line as a person writes it: a video, channel or playlist id, or a YouTube link to one (`watch?v=`,
    /// `youtu.be/`, `/channel/UC…`, `list=`). Shape decides, so a pasted link works as well as an id.
    pub fn parse(line: &str) -> Option<ShareTarget> {
        let t = line.trim();
        if t.is_empty() {
            return None;
        }
        let param = |k: &str| t.split(['?', '&']).find_map(|p| p.strip_prefix(&format!("{k}="))).map(|v| v.split('#').next().unwrap_or(v));
        let after = |k: &str| t.split_once(k).map(|(_, r)| r.split(['/', '?', '#', '&']).next().unwrap_or(r));
        if let Some(list) = param("list").filter(|_| param("v").is_none()) {
            return playlist(list);
        }
        let candidate = param("v").or_else(|| after("youtu.be/")).or_else(|| after("/channel/")).or_else(|| after("/shorts/")).unwrap_or(t);
        if let Ok(v) = candidate.parse::<VideoId>() {
            return Some(ShareTarget::Video(v));
        }
        if let Ok(c) = candidate.parse::<ChannelId>() {
            return Some(ShareTarget::Channel(c));
        }
        playlist(candidate)
    }

    /// The canonical form, as stored (a link's target, a cleaned settings line).
    pub fn code(&self) -> String {
        match self {
            ShareTarget::Video(v) => v.to_string(),
            ShareTarget::Channel(c) => c.to_string(),
            ShareTarget::Playlist(p) => p.clone(),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            ShareTarget::Video(_) => "video",
            ShareTarget::Channel(_) => "channel",
            ShareTarget::Playlist(_) => "playlist",
        }
    }
}

/// YouTube's playlist ids start with two capitals (`PL`, `UU`, `OL`, `FL`, `RD`); tubekeep's own with `tk-`.
fn playlist(s: &str) -> Option<ShareTarget> {
    let ok_chars = s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    let youtube = s.len() >= 12 && s.as_bytes()[..2].iter().all(u8::is_ascii_uppercase);
    let own = s.starts_with("tk-") && s.len() > 3;
    (ok_chars && s.len() <= 64 && (youtube || own)).then(|| ShareTarget::Playlist(s.to_owned()))
}

/// The groups of targets a list names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Targets {
    pub videos: Vec<String>,
    pub channels: Vec<String>,
    pub playlists: Vec<String>,
}

impl Targets {
    pub fn of(lines: &[String]) -> Targets {
        let mut t = Targets::default();
        for target in lines.iter().filter_map(|l| ShareTarget::parse(l)) {
            t.add(&target);
        }
        t
    }

    pub fn add(&mut self, target: &ShareTarget) {
        match target {
            ShareTarget::Video(v) => self.videos.push(v.to_string()),
            ShareTarget::Channel(c) => self.channels.push(c.to_string()),
            ShareTarget::Playlist(p) => self.playlists.push(p.clone()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.videos.is_empty() && self.channels.is_empty() && self.playlists.is_empty()
    }

    /// Does the list name this video: itself, its channel, or a playlist that holds it?
    pub fn names(&self, video: &VideoId, channel: &ChannelId, in_playlists: &[String]) -> bool {
        self.videos.iter().any(|v| v == video.as_str())
            || self.channels.iter().any(|c| c == channel.as_str())
            || in_playlists.iter().any(|p| self.playlists.contains(p))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharingSettings {
    /// Off: every page under `/s/` answers "not found", links included.
    pub enabled: bool,
    /// The public list at `/s/` of everything on the allow list. Off: only direct pages and share links.
    pub catalogue: bool,
    /// The catalogue's heading.
    pub title: String,
    /// What a shared video's page shows besides the video, its title, channel and date.
    pub show_description: bool,
    pub show_subtitles: bool,
    pub show_comments: bool,
    /// Public: videos, channels and playlists (ids or YouTube links, one per line).
    pub allow: Vec<String>,
    /// Never public, whatever the allow list or a link says.
    pub deny: Vec<String>,
}

impl Default for SharingSettings {
    fn default() -> Self {
        SharingSettings {
            enabled: false,
            catalogue: false,
            title: "Shared videos".into(),
            show_description: true,
            show_subtitles: true,
            show_comments: false,
            allow: Vec::new(),
            deny: Vec::new(),
        }
    }
}

impl SharingSettings {
    /// Every allow and deny line must name something: a typo must not silently publish or hide nothing.
    pub fn check(&self) -> Result<(), String> {
        for (list, lines) in [("public", &self.allow), ("never public", &self.deny)] {
            if let Some(bad) = lines.iter().find(|l| !l.trim().is_empty() && ShareTarget::parse(l).is_none()) {
                return Err(format!("sharing, {list}: {bad:?} is not a video, channel or playlist id or link"));
            }
        }
        if self.title.chars().count() > 120 {
            return Err("sharing: the title is longer than 120 characters".into());
        }
        Ok(())
    }

    /// May a public page show this video? `grant` is the share link the visitor came by, if any.
    pub fn allows(&self, video: &VideoId, channel: &ChannelId, in_playlists: &[String], grant: Option<&ShareTarget>) -> bool {
        if !self.enabled || Targets::of(&self.deny).names(video, channel, in_playlists) {
            return false;
        }
        let granted = grant.is_some_and(|g| {
            let mut t = Targets::default();
            t.add(g);
            t.names(video, channel, in_playlists)
        });
        granted || Targets::of(&self.allow).names(video, channel, in_playlists)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: &str = "jNQXAC9IVRw";
    const C: &str = "UC4QobU6STFB0P71PMvOGN5A";

    fn ids() -> (VideoId, ChannelId) {
        (V.parse().expect("v"), C.parse().expect("c"))
    }

    #[test]
    fn lines_are_read_by_their_shape() {
        let (v, c) = ids();
        for line in [V, "https://www.youtube.com/watch?v=jNQXAC9IVRw&t=3", "https://youtu.be/jNQXAC9IVRw?si=x", " jNQXAC9IVRw "] {
            assert_eq!(ShareTarget::parse(line), Some(ShareTarget::Video(v.clone())), "{line}");
        }
        assert_eq!(ShareTarget::parse("https://www.youtube.com/channel/UC4QobU6STFB0P71PMvOGN5A/videos"), Some(ShareTarget::Channel(c)));
        assert_eq!(
            ShareTarget::parse("https://www.youtube.com/playlist?list=PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf"),
            Some(ShareTarget::Playlist("PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf".into()))
        );
        assert_eq!(ShareTarget::parse("tk-abc123"), Some(ShareTarget::Playlist("tk-abc123".into())));
        for bad in ["", "hello", "../../etc", "tk-", "PL<script>xxxxxxxx", "plabcdefghijkl"] {
            assert_eq!(ShareTarget::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn nothing_is_public_unless_said_and_the_deny_list_wins() {
        let (v, c) = ids();
        let mut s = SharingSettings { allow: vec![C.into()], ..SharingSettings::default() };
        assert!(!s.allows(&v, &c, &[], None), "off by default, even when listed");
        s.enabled = true;
        assert!(s.allows(&v, &c, &[], None), "its channel is public");
        s.allow.clear();
        assert!(!s.allows(&v, &c, &[], None), "nothing listed: nothing public");
        let link = ShareTarget::Video(v.clone());
        assert!(s.allows(&v, &c, &[], Some(&link)), "a link to it");
        let other: VideoId = "aaaaaaaaaaa".parse().expect("v");
        assert!(!s.allows(&other, &c, &[], Some(&link)), "a link to one video opens no other");
        let pl = ShareTarget::Playlist("PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf".into());
        assert!(s.allows(&other, &c, &["PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf".into()], Some(&pl)), "a playlist link opens its videos");
        s.deny = vec![V.into()];
        assert!(!s.allows(&v, &c, &[], Some(&link)), "never public beats a link");
        s.allow = vec![C.into()];
        assert!(!s.allows(&v, &c, &[], None), "and the allow list");
        assert!(s.allows(&other, &c, &[], None), "the rest of the channel stays public");
    }

    #[test]
    fn a_line_that_names_nothing_is_refused() {
        let s = SharingSettings { allow: vec![V.into(), "oops".into()], ..SharingSettings::default() };
        assert!(s.check().is_err());
        assert!(SharingSettings::default().check().is_ok());
    }
}

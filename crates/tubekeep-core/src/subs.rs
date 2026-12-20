//! Subscriptions and the scheduler's settings: what a channel or playlist subscription is, how
//! much of it a scan looks at, and when the server does things on its own.
//!
//! Read from TubeArchivist (`download/src/subscriptions.py`, `channel/src/remote_query.py`): a scan lists each
//! subscribed channel's tabs (`/videos`, `/shorts`, `/streams`) and each playlist with a flat extraction capped
//! at a per-tab size (`0` = that tab is off, no size = everything), then queues what is neither indexed, queued
//! nor ignored, pausing `sleep_interval` × [0.5, 1.5) between requests. A channel can override each size.

use crate::Keep;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// A channel tab a scan can list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    Videos,
    Shorts,
    Streams,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Videos, Tab::Shorts, Tab::Streams];

    /// The tab's path on YouTube (`/channel/<id>/<path>`).
    pub fn path(self) -> &'static str {
        match self {
            Tab::Videos => "videos",
            Tab::Shorts => "shorts",
            Tab::Streams => "streams",
        }
    }
}

/// How much of a tab or playlist a scan looks at, newest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// Not looked at.
    Off,
    /// The newest this many.
    Last(u32),
    /// Everything (one request per ~30–100 entries: expensive on a big channel).
    All,
}

impl Limit {
    /// The `--playlist-items` cap, `None` for everything; `Off` is never listed.
    pub fn cap(self) -> Option<u32> {
        match self {
            Limit::Off => Some(0),
            Limit::Last(n) => Some(n),
            Limit::All => None,
        }
    }
}

/// Text form, used by the API, the CLI and the store: `off`, `all`, or a number (`0` reads as `off`).
impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Limit::Off => f.write_str("off"),
            Limit::All => f.write_str("all"),
            Limit::Last(n) => write!(f, "{n}"),
        }
    }
}

impl FromStr for Limit {
    type Err = String;
    fn from_str(s: &str) -> Result<Limit, String> {
        match s.trim() {
            "off" | "0" => Ok(Limit::Off),
            "all" => Ok(Limit::All),
            n => n.parse::<u32>().map(Limit::Last).map_err(|_| format!("a limit is `off`, `all` or a number of videos, not {s:?}")),
        }
    }
}

impl Serialize for Limit {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Limit::Last(n) => s.serialize_u32(*n),
            other => s.collect_str(other),
        }
    }
}

impl<'de> Deserialize<'de> for Limit {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Limit, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            N(u32),
            S(String),
        }
        match Raw::deserialize(d)? {
            Raw::N(0) => Ok(Limit::Off),
            Raw::N(n) => Ok(Limit::Last(n)),
            Raw::S(s) => s.parse().map_err(serde::de::Error::custom),
        }
    }
}

/// A subscription's own sizes; a missing one takes the library's default ([`SubscriptionSettings`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub videos: Option<Limit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shorts: Option<Limit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streams: Option<Limit>,
    /// A playlist subscription's size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playlist: Option<Limit>,
    /// Queue what this subscription finds as audio only (podcasts, music): no video stream is fetched.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub audio_only: bool,
}

impl Limits {
    pub fn tab(&self, tab: Tab) -> Option<Limit> {
        match tab {
            Tab::Videos => self.videos,
            Tab::Shorts => self.shorts,
            Tab::Streams => self.streams,
        }
    }

    pub fn set_tab(&mut self, tab: Tab, limit: Option<Limit>) {
        match tab {
            Tab::Videos => self.videos = limit,
            Tab::Shorts => self.shorts = limit,
            Tab::Streams => self.streams = limit,
        }
    }
}

/// The library's subscription defaults (TA's `config.subscriptions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubscriptionSettings {
    /// Newest videos looked at per scan, per channel (TA: `channel_size`, default 50).
    pub videos: Limit,
    /// Shorts (TA: `shorts_channel_size`).
    pub shorts: Limit,
    /// Past live streams (TA: `live_channel_size`).
    pub streams: Limit,
    /// Entries of a subscribed playlist (TA: `playlist_size`).
    pub playlist: Limit,
    /// What a newly subscribed channel's videos become.
    pub keep: Keep,
    /// Download what a scheduled scan found right away (TA: `auto_start`).
    pub auto_start: bool,
}

impl Default for SubscriptionSettings {
    fn default() -> Self {
        SubscriptionSettings {
            videos: Limit::Last(50),
            shorts: Limit::Last(50),
            streams: Limit::Last(50),
            playlist: Limit::Last(50),
            keep: Keep::Archive,
            auto_start: true,
        }
    }
}

impl SubscriptionSettings {
    /// The size used for a tab: the subscription's own, else the library's.
    pub fn tab(&self, own: &Limits, tab: Tab) -> Limit {
        own.tab(tab).unwrap_or(match tab {
            Tab::Videos => self.videos,
            Tab::Shorts => self.shorts,
            Tab::Streams => self.streams,
        })
    }

    pub fn playlist(&self, own: &Limits) -> Limit {
        own.playlist.unwrap_or(self.playlist)
    }
}

/// When the server works on its own. Times are the server's local time (`TZ`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleSettings {
    /// Rescan the subscriptions every this many hours; 0 = only by hand.
    pub scan_every_hours: u32,
    /// Refresh what is due once a day at this hour (0–23); none = only by hand.
    pub refresh_at_hour: Option<u8>,
    /// Back up the index once a day at this hour; none = never.
    pub backup_at_hour: Option<u8>,
    /// How much the nightly refresh does.
    pub refresh: RefreshLimits,
}

impl Default for ScheduleSettings {
    fn default() -> Self {
        ScheduleSettings { scan_every_hours: 8, refresh_at_hour: Some(3), backup_at_hour: Some(4), refresh: RefreshLimits::default() }
    }
}

/// The nightly refresh's pace (docs/REFRESH.md "Schedule"). Every number is requests to YouTube, so the defaults
/// follow TA's pacing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RefreshLimits {
    /// A video is looked at again once its last check is this old (TA: 90).
    pub interval_days: u32,
    /// A video held as gone is looked at again after this many days.
    pub gone_days: u32,
    /// Videos whose subtitles are fetched again per night: the ladder, then the missing ones that failed lately.
    pub subtitles_per_night: u32,
    /// Videos of the slow lane per night: old videos that never had a track the settings now want (a language
    /// added later, machine translations), filled bit by bit.
    pub slow_per_night: u32,
}

impl Default for RefreshLimits {
    fn default() -> Self {
        RefreshLimits { interval_days: 90, gone_days: 7, subtitles_per_night: 60, slow_per_night: 10 }
    }
}

/// Messages through [Apprise](https://github.com/caronc/apprise) (the `apprise` program, as TA does).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifySettings {
    /// Apprise URLs (`tgram://…`, `mailto://…`, `ntfy://…`); empty = no messages.
    pub urls: Vec<String>,
    /// A message when a run downloaded something.
    pub on_downloads: bool,
    /// A message when a task needs a human: bot wall, a broken setup, failed items, YouTube throttling.
    pub on_problems: bool,
    /// A message when a scan found new videos.
    pub on_scan: bool,
}

/// Copies of the index (`VACUUM INTO`): everything else is already plain files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupSettings {
    /// How many daily copies to keep; 0 = no backups.
    pub keep: u32,
}

impl Default for BackupSettings {
    fn default() -> Self {
        BackupSettings { keep: 7 }
    }
}

impl ScheduleSettings {
    pub fn check(&self) -> Result<(), String> {
        for (what, h) in [("refresh_at_hour", self.refresh_at_hour), ("backup_at_hour", self.backup_at_hour)] {
            if h.is_some_and(|h| h > 23) {
                return Err(format!("schedule.{what} is an hour of the day, 0–23"));
            }
        }
        if self.scan_every_hours > 24 * 30 {
            return Err("schedule.scan_every_hours is at most 720 (30 days)".into());
        }
        Ok(())
    }
}

impl NotifySettings {
    pub fn check(&self) -> Result<(), String> {
        for u in &self.urls {
            if !u.contains("://") || u.chars().any(char::is_whitespace) {
                return Err(format!("notifications: {u:?} is not an Apprise URL (scheme://…)"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_read_and_write() {
        for (text, l) in [("off", Limit::Off), ("0", Limit::Off), ("all", Limit::All), ("50", Limit::Last(50))] {
            assert_eq!(text.parse::<Limit>(), Ok(l));
        }
        assert!("-1".parse::<Limit>().is_err());
        let own: Limits = serde_json::from_str(r#"{"videos": 500, "shorts": "off", "streams": 0}"#).expect("limits");
        assert_eq!((own.videos, own.shorts, own.streams), (Some(Limit::Last(500)), Some(Limit::Off), Some(Limit::Off)));
        assert_eq!(serde_json::to_string(&own).expect("json"), r#"{"videos":500,"shorts":"off","streams":"off"}"#);
        let lib = SubscriptionSettings::default();
        assert_eq!(lib.tab(&own, Tab::Videos), Limit::Last(500), "own size wins");
        assert_eq!(lib.tab(&Limits::default(), Tab::Shorts), Limit::Last(50), "else the library's");
        assert_eq!(Limit::All.cap(), None);
    }

    #[test]
    fn schedule_checks() {
        assert!(ScheduleSettings::default().check().is_ok());
        assert!(ScheduleSettings { refresh_at_hour: Some(24), ..ScheduleSettings::default() }.check().is_err());
        assert!(NotifySettings { urls: vec!["ntfy://host/topic".into()], ..NotifySettings::default() }.check().is_ok());
        assert!(NotifySettings { urls: vec!["not a url".into()], ..NotifySettings::default() }.check().is_err());
    }
}

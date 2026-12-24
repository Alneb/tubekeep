//! tubekeep's domain types. Everything else speaks in these, never in bare strings.
//!
//! The rule (house style, "make bugs compile errors"): an id is parsed ONCE, at the edge, into a newtype
//! that cannot hold an invalid value. A `VideoId` in hand is always 11 characters of YouTube's alphabet, or an own
//! video's `own-…` (docs/MANUAL.md), so the file layer can put it in a path and the store can use it as a key without
//! re-checking. What asks YouTube takes a [`YtVideoId`] or a [`YtChannelId`]: an own one does not compile there.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

pub mod jellyfin;
pub mod playlist;
pub mod problems;
pub mod query;
pub mod sharing;
mod subs;
mod target;
pub mod watch;
pub use jellyfin::{JellyfinSettings, UserPair};
pub use playlist::{Playlist, PlaylistEntry};
pub use query::{Query, Scope};
pub use subs::{BackupSettings, Limit, Limits, NotifySettings, RefreshLimits, ScheduleSettings, SubscriptionSettings, Tab};
pub use target::{Target, parse_target};

/// Why a string was refused as an id or a URL. Each variant says what was wrong, for the user.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum IdError {
    #[error("not a YouTube video id (11 characters of A–Z a–z 0–9 - _): {0:?}")]
    Video(String),
    #[error("not a YouTube channel id (UC + 22 characters): {0:?}")]
    Channel(String),
    #[error("not a YouTube video: {0} is one of your own")]
    OwnVideo(String),
    #[error("not a YouTube channel: {0} is one of your own")]
    OwnChannel(String),
    #[error("not a YouTube playlist id: {0:?}")]
    Playlist(String),
    #[error("not a YouTube URL or id tubekeep understands: {0:?}")]
    Url(String),
}

/// YouTube's id alphabet (URL-safe base64).
fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// Declares a validated string newtype: `FromStr`, `Display`, `as_str`, serde as a plain string (validated
/// on the way in, so a corrupt database or JSON file cannot smuggle a bad id past the type).
macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident, $err:ident, $valid:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl FromStr for $name {
            type Err = IdError;
            fn from_str(s: &str) -> Result<Self, IdError> {
                let valid: fn(&str) -> bool = $valid;
                if valid(s) { Ok(Self(s.to_owned())) } else { Err(IdError::$err(s.to_owned())) }
            }
        }
        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(s: String) -> Result<Self, IdError> {
                s.parse()
            }
        }
        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

/// An own video's id: `own-` and 16 lower-case hexadecimal digits. Never YouTube's 11 characters.
const OWN_VIDEO: &str = "own-";
/// An own channel's id: `ownc-` and 16 lower-case hexadecimal digits. Never YouTube's `UC…`.
const OWN_CHANNEL: &str = "ownc-";

fn is_yt_video(s: &str) -> bool {
    s.len() == 11 && s.chars().all(is_id_char)
}

fn is_yt_channel(s: &str) -> bool {
    s.len() == 24 && s.starts_with("UC") && s.chars().all(is_id_char)
}

fn is_own(prefix: &str, s: &str) -> bool {
    s.strip_prefix(prefix).is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

id_type!(
    /// A video of the library: YouTube's (11 characters of `[A-Za-z0-9_-]`) or one of the user's own (`own-…`).
    /// [`VideoId::youtube`] tells them apart.
    VideoId,
    Video,
    |s| is_yt_video(s) || is_own(OWN_VIDEO, s)
);
id_type!(
    /// A channel of the library: YouTube's (`UC` and 22 characters of `[A-Za-z0-9_-]`) or an own one (`ownc-…`).
    ChannelId,
    Channel,
    |s| is_yt_channel(s) || is_own(OWN_CHANNEL, s)
);

/// A general id YouTube knows: everything that asks YouTube (or SponsorBlock, or Return YouTube Dislike) about an id
/// takes this type. It reads as the general id wherever the library is meant (`Deref`).
macro_rules! yt_type {
    ($(#[$doc:meta])* $name:ident, $general:ident, $valid:expr, $bad:ident, $own:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name($general);

        impl $general {
            /// The id as YouTube knows it; `None` for one of the user's own.
            pub fn youtube(&self) -> Option<$name> {
                let valid: fn(&str) -> bool = $valid;
                valid(&self.0).then(|| $name(self.clone()))
            }

            /// One of the user's own, which YouTube knows nothing of.
            pub fn is_own(&self) -> bool {
                self.youtube().is_none()
            }
        }
        impl std::ops::Deref for $name {
            type Target = $general;
            fn deref(&self) -> &$general {
                &self.0
            }
        }
        impl FromStr for $name {
            type Err = IdError;
            fn from_str(s: &str) -> Result<Self, IdError> {
                let id: $general = s.parse().map_err(|_| IdError::$bad(s.to_owned()))?;
                id.youtube().ok_or_else(|| IdError::$own(s.to_owned()))
            }
        }
        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(s: String) -> Result<Self, IdError> {
                s.parse()
            }
        }
        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0.into()
            }
        }
        impl From<$name> for $general {
            fn from(id: $name) -> $general {
                id.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

yt_type!(
    /// A video YouTube knows: what may be asked about there, queued and refreshed.
    YtVideoId,
    VideoId,
    is_yt_video,
    Video,
    OwnVideo
);
yt_type!(
    /// A channel YouTube knows.
    YtChannelId,
    ChannelId,
    is_yt_channel,
    Channel,
    OwnChannel
);

impl VideoId {
    /// The own video id for a file's fingerprint: the same contents, the same id.
    pub fn own(fingerprint: u64) -> VideoId {
        VideoId(format!("{OWN_VIDEO}{fingerprint:016x}"))
    }
}

impl ChannelId {
    /// An own channel's id from a random number.
    pub fn own(random: u64) -> ChannelId {
        ChannelId(format!("{OWN_CHANNEL}{random:016x}"))
    }
}

id_type!(
    /// A playlist id. Shape-based rather than a list of prefixes (PL, UU, OL, FL, RD, …): YouTube adds
    /// prefixes over time, so any 2-letter uppercase prefix with 10–64 id characters after it is accepted.
    PlaylistId,
    Playlist,
    |s| (12..=66).contains(&s.len()) && s.chars().take(2).all(|c| c.is_ascii_uppercase()) && s.chars().all(is_id_char)
);

/// How a video is kept. Every download is kept until someone deletes it: tubekeep never deletes on its own.
/// New videos are always `Archive`; `WatchLater` is read from older sidecars and imports and means the same.
/// (A person's *Watch later* list is separate per-user state.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "keep", rename_all = "snake_case")]
pub enum Keep {
    /// Keep forever; the point is that it may disappear from YouTube.
    Archive,
    /// Delete this many days after it was watched to the end. Promotable to `Archive` at any time.
    WatchLater { delete_after_watched_days: u16 },
}

impl Keep {
    /// The watch-later default: a week after watching.
    pub const WATCH_LATER_DEFAULT: Keep = Keep::WatchLater { delete_after_watched_days: 7 };

    /// Short text form, used by the CLI and the store: `archive` or `watch-later:<days>`.
    pub fn to_code(self) -> String {
        match self {
            Keep::Archive => "archive".into(),
            Keep::WatchLater { delete_after_watched_days } => format!("watch-later:{delete_after_watched_days}"),
        }
    }
}

impl FromStr for Keep {
    type Err = String;
    /// Accepts `archive`, `watch-later` (7 days) and `watch-later:<days>`.
    fn from_str(s: &str) -> Result<Self, String> {
        match s.split_once(':') {
            None if s == "archive" => Ok(Keep::Archive),
            None if s == "watch-later" => Ok(Keep::WATCH_LATER_DEFAULT),
            Some(("watch-later", days)) => days
                .parse()
                .map(|d| Keep::WatchLater { delete_after_watched_days: d })
                .map_err(|_| format!("watch-later days must be a number 0–65535, got {days:?}")),
            _ => Err(format!("keep must be `archive`, `watch-later` or `watch-later:<days>`, got {s:?}")),
        }
    }
}

/// Whether YouTube still serves a video. The archive's reason to exist is the day this stops being
/// `Public`/`Unlisted`, so it is a first-class, typed state with the date it changed (kept by the store).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Public,
    Unlisted,
    Private,
    Deleted,
    MembersOnly,
    AgeRestricted,
    RegionBlocked,
    /// yt-dlp reported something tubekeep does not model yet; the raw text stays in the log.
    Unknown,
}

impl Availability {
    pub fn as_str(self) -> &'static str {
        match self {
            Availability::Public => "public",
            Availability::Unlisted => "unlisted",
            Availability::Private => "private",
            Availability::Deleted => "deleted",
            Availability::MembersOnly => "members_only",
            Availability::AgeRestricted => "age_restricted",
            Availability::RegionBlocked => "region_blocked",
            Availability::Unknown => "unknown",
        }
    }

    /// In words, for messages: "YouTube does not serve this video: {words}".
    pub fn words(self) -> &'static str {
        match self {
            Availability::Public => "it is public",
            Availability::Unlisted => "it is unlisted",
            Availability::Private => "it is private",
            Availability::Deleted => "it was removed, or never existed",
            Availability::MembersOnly => "it is for channel members only",
            Availability::AgeRestricted => "it is age-restricted",
            Availability::RegionBlocked => "it is blocked in this country",
            Availability::Unknown => "for a reason it did not name",
        }
    }

    /// From yt-dlp's `availability` field (`public`, `unlisted`, `private`, `premium_only`,
    /// `subscriber_only`, `needs_auth`). Missing or new values map to `Unknown`, never to a guess.
    pub fn from_ytdlp(s: Option<&str>) -> Availability {
        match s {
            Some("public") => Availability::Public,
            Some("unlisted") => Availability::Unlisted,
            Some("private") => Availability::Private,
            Some("subscriber_only" | "premium_only") => Availability::MembersOnly,
            Some("needs_auth") => Availability::AgeRestricted,
            _ => Availability::Unknown,
        }
    }

    pub const ALL: [Availability; 8] = [
        Availability::Public,
        Availability::Unlisted,
        Availability::Private,
        Availability::Deleted,
        Availability::MembersOnly,
        Availability::AgeRestricted,
        Availability::RegionBlocked,
        Availability::Unknown,
    ];

    pub fn parse(s: &str) -> Option<Availability> {
        Availability::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

/// What kind of upload it is; decided from yt-dlp's metadata, used by the UI's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoKind {
    Video,
    Short,
    Live,
}

impl VideoKind {
    pub fn as_str(self) -> &'static str {
        match self {
            VideoKind::Video => "video",
            VideoKind::Short => "short",
            VideoKind::Live => "live",
        }
    }
    pub fn parse(s: &str) -> Option<VideoKind> {
        [VideoKind::Video, VideoKind::Short, VideoKind::Live].into_iter().find(|k| k.as_str() == s)
    }
}

/// The library's settings, kept in `<library>/.tubekeep/settings.json` (so they survive an index rebuild).
/// Every field has a default: a partial or older file reads fine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub downloads: DownloadSettings,
    pub subscriptions: SubscriptionSettings,
    pub schedule: ScheduleSettings,
    pub notifications: NotifySettings,
    pub backups: BackupSettings,
    pub jellyfin: JellyfinSettings,
    pub files: FileSettings,
    /// The public pages under `/s/` (docs/SHARING.md).
    pub sharing: sharing::SharingSettings,
}

/// Bringing the media files already kept in line with the download settings, slowly, in the background: the
/// container ([`DownloadSettings::container`]: MP4 files become MKV when it says MKV; MKV files are never made
/// MP4), what goes inside ([`DownloadSettings::embed_subtitles`], [`DownloadSettings::embed_metadata`]) and
/// SponsorBlock's segments as chapters (always). One rewrite per file, nothing re-encoded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSettings {
    /// Off: files are written as they are downloaded and never touched again.
    pub update_existing: bool,
    /// The average disk traffic of the rewrites, in MiB/s (reading and writing counted): the job rests between
    /// files to stay under it.
    pub max_mib_per_s: u32,
    /// Free space (GiB) that must be left on the disk after a copy; a file that would go under waits.
    pub reserve_gib: u32,
}

impl Default for FileSettings {
    fn default() -> Self {
        FileSettings { update_existing: true, max_mib_per_s: 20, reserve_gib: 20 }
    }
}

impl FileSettings {
    pub fn check(&self) -> Result<(), String> {
        if !(1..=2000).contains(&self.max_mib_per_s) {
            return Err(format!("files.max_mib_per_s is 1–2000, not {}", self.max_mib_per_s));
        }
        Ok(())
    }
}

impl Settings {
    /// Refuses values that would be a mistake rather than a choice (a typo with three extra zeros).
    pub fn check(&self) -> Result<(), String> {
        self.downloads.comments.check()?;
        self.downloads.check()?;
        self.schedule.check()?;
        self.jellyfin.check()?;
        self.files.check()?;
        self.sharing.check()?;
        self.notifications.check()
    }
}

/// Download settings (TA's `config.downloads`, typed). Defaults: see `docs/YOUTUBE.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadSettings {
    /// yt-dlp `-f`. Default: best video + best audio, else the best single file.
    pub format: String,
    /// yt-dlp `-S`, empty = yt-dlp's own order.
    pub format_sort: String,
    /// Videos longer than this many minutes get at most [`long_video_max_height`](Self::long_video_max_height)
    /// (0: no limit by length). Long videos are often talks or still pictures, where the extra resolution is
    /// mostly disk.
    pub long_video_minutes: u32,
    /// The resolution limit for long videos, as a height (1080 = 1080p). Like *Video quality*: the largest at or
    /// under it, a bigger one only when there is nothing smaller.
    pub long_video_max_height: u32,
    /// Long videos (see [`long_video_minutes`](Self::long_video_minutes)) are kept as audio only: talks,
    /// podcasts and music over a still picture.
    pub long_video_audio_only: bool,
    /// Container for merged streams. MKV keeps AV1/VP9 + Opus as served (no forced MP4 remux, unlike TA).
    pub container: Container,
    /// Also put the subtitles inside the video file (MKV, MP4, WebM), after the download; the separate subtitle
    /// files stay.
    pub embed_subtitles: bool,
    /// Also write the title, channel, date, description and the thumbnail into the file's own tags (yt-dlp
    /// `--embed-metadata --embed-thumbnail`), and in an MKV the whole info.json as an attachment
    /// (`--embed-info-json`), for players and tools given only the file. The sidecars stay the source.
    pub embed_metadata: bool,
    /// New videos go to the top of the queue and are downloaded first (newest added first); off: to the end, in the
    /// order they came (TubeArchivist's). Videos made "next" come first either way.
    pub queue_newest_first: bool,
    /// Which other-language audio tracks (dubs) to keep next to the original one.
    pub dubs: Dubs,
    /// Only dubs in these languages (`es`, `pt-BR`; a bare language matches its regions too). Empty: every language.
    pub dub_langs: Vec<String>,
    /// Comments: how many, and when (see [`CommentLimits`]).
    pub comments: CommentLimits,
    /// Keep the automatic captions in the video's own language.
    pub auto_captions_original_language: bool,
    /// Subtitles written by people: only in these languages (`es`, `pt-BR`; a bare language takes its regions),
    /// plus the video's own language. Empty: every one the video has. Each is a request.
    pub subtitle_langs: Vec<String>,
    /// Also keep automatic captions in these languages (YouTube's machine translation, `es`, `de`) where the video
    /// has no subtitle written by a person in that language. Each one is a request: keep the list short.
    pub auto_caption_langs: Vec<String>,
    /// Speed cap in KiB/s, none = unlimited.
    pub rate_limit_kib: Option<u32>,
    /// Below this speed (KiB/s) yt-dlp assumes YouTube is throttling the stream and fetches a fresh URL
    /// (`--throttled-rate`; TA's `throttledratelimit`). None = never.
    pub throttled_rate_kib: Option<u32>,
    /// A PO-token provider (the bgutil HTTP server, as TA's `pot_provider_url`): passed to yt-dlp's
    /// `bgutil-ytdlp-pot-provider` plugin when set. Needs the plugin next to yt-dlp; ignored without it.
    pub pot_provider_url: Option<String>,
    /// Base pause between two requests to YouTube (two videos, two listings), in seconds; each pause is this
    /// × [0.5, 1.5) (TA's `sleep_interval`, default 10 there too).
    pub pause_seconds: u32,
}

impl DownloadSettings {
    pub fn check(&self) -> Result<(), String> {
        if let Some(u) = &self.pot_provider_url
            && !(u.starts_with("http://") || u.starts_with("https://"))
        {
            return Err(format!("downloads.pot_provider_url must be an http(s) URL, not {u:?}"));
        }
        if self.pause_seconds > 3600 {
            return Err(format!("downloads.pause_seconds is at most 3600, not {}", self.pause_seconds));
        }
        // An empty `-f` or a pasted line break would fail every download, not one.
        if self.format.trim().is_empty() {
            return Err("downloads.format is empty (yt-dlp's own choice is `bv*+ba/b`)".into());
        }
        for (key, v) in [("format", &self.format), ("format_sort", &self.format_sort)] {
            if v.chars().any(char::is_control) {
                return Err(format!("downloads.{key} has a line break or another control character"));
            }
        }
        Ok(())
    }
}

impl Default for DownloadSettings {
    fn default() -> Self {
        DownloadSettings {
            format: "bv*+ba/b".into(),
            format_sort: String::new(),
            long_video_minutes: 0,
            long_video_max_height: 1080,
            long_video_audio_only: false,
            container: Container::Mkv,
            embed_subtitles: false,
            embed_metadata: false,
            queue_newest_first: false,
            dubs: Dubs::Off,
            dub_langs: Vec::new(),
            comments: CommentLimits::default(),
            auto_captions_original_language: true,
            auto_caption_langs: Vec::new(),
            subtitle_langs: Vec::new(),
            rate_limit_kib: None,
            throttled_rate_kib: None,
            pot_provider_url: None,
            pause_seconds: 10,
        }
    }
}

/// Other-language audio tracks. YouTube marks each dub as made by people or generated by its AI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dubs {
    /// Only the original audio.
    #[default]
    Off,
    /// Dubs recorded by people; YouTube's automatic (AI) dubs are left out.
    Human,
    /// Every dub, the automatic ones too.
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Container {
    Mkv,
    Mp4,
}

impl Container {
    pub fn ext(self) -> &'static str {
        match self {
            Container::Mkv => "mkv",
            Container::Mp4 => "mp4",
        }
    }
}

/// How comments are fetched: a light pass with the download, one deeper pass later, when the video has settled.
///
/// The cost model (yt-dlp 2026.10, measured on a real video): one request to YouTube brings a
/// page of ~20 top-level comments, or the first ~10 replies of one thread. So top-level comments are the cheap
/// ones, a thread's first 10 replies cost exactly one request, and deeper replies cost a request per 10.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommentLimits {
    /// At download: at most this many comments (0: no comments at all, ever).
    pub max: u32,
    /// When the first comments are read: in the same call as the video, or after the video is filed (as
    /// TubeArchivist does), so a comment problem never touches the download.
    pub when: CommentTiming,
    /// Replies kept per thread when the video has more comments than the cap; 10 = one request per thread.
    /// When the video has fewer comments than the cap, every reply is kept.
    pub replies_per_thread: u32,
    pub sort: CommentSort,
    /// The deeper pass: at most this many, merged into what was kept (0: never).
    pub deep_max: u32,
    /// The deeper pass runs at the first refresh this many days after publication (comments pile up in the
    /// first days; by then most have arrived).
    pub deep_after_days: u32,
    /// At most this many deeper passes per refresh run (one a night), the youngest videos first: the rest wait
    /// for the next nights. A deeper pass is the costliest thing tubekeep asks of YouTube (~250 requests for
    /// 5,000 comments), and a batch of them is what a bot wall answers.
    pub deep_per_night: u32,
    /// Videos imported from TubeArchivist get the deeper pass too (TA's comments are merged into, never dropped).
    /// Off: TA's comments stay as they came.
    pub deep_imported: bool,
    /// Pause between two requests to YouTube while comments are fetched, in milliseconds.
    pub pause_ms: u32,
}

impl Default for CommentLimits {
    fn default() -> Self {
        CommentLimits {
            max: 1000,
            when: CommentTiming::WithDownload,
            replies_per_thread: 10,
            sort: CommentSort::Top,
            deep_max: 5000,
            deep_after_days: 7,
            deep_per_night: 2,
            deep_imported: false,
            pause_ms: 500,
        }
    }
}

impl CommentLimits {
    pub fn check(&self) -> Result<(), String> {
        let within =
            |what: &str, v: u32, max: u32| if v > max { Err(format!("comments.{what} is at most {max}, not {v}")) } else { Ok(()) };
        within("max", self.max, 100_000)?;
        within("deep_max", self.deep_max, 500_000)?;
        within("replies_per_thread", self.replies_per_thread, 10_000)?;
        within("deep_after_days", self.deep_after_days, 3650)?;
        within("deep_per_night", self.deep_per_night, 1000)?;
        within("pause_ms", self.pause_ms, 60_000)?;
        if self.deep_max > 0 && self.deep_max < self.max {
            return Err(format!(
                "comments.deep_max ({}) is the deeper pass: it cannot be below comments.max ({}); 0 turns it off",
                self.deep_max, self.max
            ));
        }
        Ok(())
    }

    /// yt-dlp's `youtube:max_comments=…` value for a pass capped at `cap`, given how many comments YouTube
    /// says the video has (`None`: unknown). Parents are never limited: they are the cheap ones.
    pub fn extractor_value(&self, cap: u32, known: Option<u64>) -> String {
        let all_fit = known.is_some_and(|n| n <= u64::from(cap));
        let per_thread = if all_fit { "all".to_owned() } else { self.replies_per_thread.to_string() };
        format!("youtube:max_comments={cap},all,all,{per_thread};comment_sort={}", self.sort.as_str())
    }
}

/// When a download reads its first comments ([`CommentLimits::when`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentTiming {
    /// With the metadata, before the video: one page load per video, but a comment problem fails the video
    /// (it is tried again later).
    #[default]
    WithDownload,
    /// A call of its own once the video is in the library (TubeArchivist's way): one page load more per
    /// video; a comment problem leaves a note and the comments wait for the deeper pass.
    AfterFiling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentSort {
    Top,
    New,
}

impl CommentSort {
    pub fn as_str(self) -> &'static str {
        match self {
            CommentSort::Top => "top",
            CommentSort::New => "new",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_ids_and_youtubes_never_mix() {
        let (own, yt): (VideoId, VideoId) = (VideoId::own(0xab), "dQw4w9WgXcQ".parse().expect("id"));
        assert_eq!(own.as_str(), "own-00000000000000ab");
        assert_eq!(own.as_str().parse::<VideoId>().expect("reads back"), own);
        assert!(own.is_own() && own.youtube().is_none());
        assert!(!yt.is_own() && yt.youtube().is_some());
        assert_eq!("own-00000000000000ab".parse::<YtVideoId>().expect_err("own"), IdError::OwnVideo("own-00000000000000ab".into()));
        for bad in ["own-00000000000000AB", "own-ab", "own-00000000000000ab/..", "own-../../../../etc"] {
            assert!(bad.parse::<VideoId>().is_err(), "{bad}");
        }
        assert!("own-1234567".parse::<YtVideoId>().is_ok(), "11 characters: YouTube's, whatever they spell");

        let c = ChannelId::own(1);
        assert!(c.is_own() && c.youtube().is_none());
        assert!(c.as_str().parse::<YtChannelId>().is_err());
        assert!(c.as_str().parse::<VideoId>().is_err() && own.as_str().parse::<ChannelId>().is_err());
        assert!(serde_json::from_str::<YtVideoId>("\"own-00000000000000ab\"").is_err(), "nor through JSON");
    }

    #[test]
    fn comment_passes() {
        let c = CommentLimits::default();
        assert_eq!(
            c.extractor_value(1000, Some(240)),
            "youtube:max_comments=1000,all,all,all;comment_sort=top",
            "everything fits: every reply"
        );
        assert_eq!(c.extractor_value(1000, Some(50_000)), "youtube:max_comments=1000,all,all,10;comment_sort=top");
        assert_eq!(c.extractor_value(10_000, None), "youtube:max_comments=10000,all,all,10;comment_sort=top", "unknown: capped");
        let old: DownloadSettings = serde_json::from_str(r#"{"comments": {"max": 50}}"#).expect("partial");
        assert_eq!((old.comments.max, old.comments.deep_max), (50, 5000), "missing keys take their defaults");
        assert!(Settings::default().check().is_ok());
        let mut s = Settings::default();
        s.downloads.comments.deep_max = 100;
        assert!(s.check().is_err(), "deeper pass below the first");
        s.downloads.comments.deep_max = 0;
        assert!(s.check().is_ok(), "0 turns it off");
        s.downloads.comments.pause_ms = 600_000;
        assert!(s.check().is_err());
    }

    #[test]
    fn format_checks() {
        let mut d = DownloadSettings::default();
        assert!(d.check().is_ok());
        d.format = "  ".into();
        assert!(d.check().is_err(), "empty -f fails every download");
        d.format = "bv*+ba/b".into();
        d.format_sort = "res:1080\n".into();
        assert!(d.check().is_err(), "pasted line break");
        d.format_sort = "res:1080,vcodec:h264,acodec:m4a".into();
        assert!(d.check().is_ok());
    }

    #[test]
    fn video_ids() {
        assert!("dQw4w9WgXcQ".parse::<VideoId>().is_ok());
        assert!("dQw4w9WgXc".parse::<VideoId>().is_err(), "10 chars");
        assert!("dQw4w9WgXc!".parse::<VideoId>().is_err(), "bad char");
        assert!("dQw4w9WgXcQQ".parse::<VideoId>().is_err(), "12 chars");
    }

    #[test]
    fn channel_and_playlist_ids() {
        assert!("UCuAXFkgsw1L7xaCfnd5JJOw".parse::<ChannelId>().is_ok());
        assert!("UXuAXFkgsw1L7xaCfnd5JJOw".parse::<ChannelId>().is_err());
        assert!("PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb".parse::<PlaylistId>().is_ok());
        assert!("UUuAXFkgsw1L7xaCfnd5JJOw".parse::<PlaylistId>().is_ok(), "uploads playlist");
        assert!("pl_lowercase_prefix".parse::<PlaylistId>().is_err());
    }

    #[test]
    fn ids_validate_through_serde() {
        let bad: Result<VideoId, _> = serde_json::from_str("\"short\"");
        assert!(bad.is_err(), "a corrupt file cannot smuggle a bad id in");
    }

    #[test]
    fn keep_codes_round_trip() {
        for k in [Keep::Archive, Keep::WATCH_LATER_DEFAULT, Keep::WatchLater { delete_after_watched_days: 30 }] {
            assert_eq!(k.to_code().parse::<Keep>(), Ok(k));
        }
        assert!("forever".parse::<Keep>().is_err());
        assert!("watch-later:x".parse::<Keep>().is_err());
    }
}

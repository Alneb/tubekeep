//! A typed view of the fields of yt-dlp's JSON that tubekeep acts on. The JSON itself is kept verbatim
//! elsewhere; this view never replaces it, so a field ignored today can still be read from the archive later.

use crate::YtError;
use serde_json::Value;
use tubekeep_core::{Availability, ChannelId, VideoId, VideoKind};

/// One subtitle language on offer and the formats YouTube serves it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubTrack {
    pub lang: String,
    pub formats: Vec<String>,
}

/// An audio track in another language than the original (a dub), as the formats describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDub {
    /// yt-dlp's `language` of the formats (`es-US`, `fr`).
    pub lang: String,
    /// Who made it, from YouTube's track name: `Some(false)` "dubbed" (people), `Some(true)` "dubbed-auto"
    /// (YouTube's AI), `None` when no format says (the label is only on the HLS copies of a track).
    pub auto: Option<bool>,
    /// An audio description for blind and low-vision viewers, not a dub.
    pub descriptive: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    pub id: VideoId,
    pub title: String,
    pub description: String,
    pub channel_id: ChannelId,
    pub channel_name: String,
    /// `@handle`, when yt-dlp reports one.
    pub channel_handle: Option<String>,
    /// `YYYY-MM-DD`, from `upload_date` (`YYYYMMDD`).
    pub upload_date: Option<String>,
    pub duration_seconds: Option<u64>,
    pub availability: Availability,
    pub kind: VideoKind,
    /// Live right now, upcoming, or just ended and still being processed: nothing final to download yet
    /// (TA skips these too; the queue waits and tries again later).
    pub live_now: bool,
    /// The video's spoken language, when YouTube declares it (often missing).
    pub language: Option<String>,
    pub tags: Vec<String>,
    /// How many comments YouTube says the video has (decides how deep a comment pass may go).
    pub comment_count: Option<u64>,
    pub manual_subs: Vec<SubTrack>,
    pub auto_subs: Vec<SubTrack>,
    /// The original audio's language, when the formats mark one.
    pub original_audio: Option<String>,
    /// The other audio languages on offer, in the order first seen.
    pub dubs: Vec<AudioDub>,
}

impl VideoInfo {
    pub fn from_json(v: &Value) -> Result<VideoInfo, YtError> {
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        let bad = |what: &str| YtError::BadOutput(format!("yt-dlp JSON without a valid `{what}`"));
        let id: VideoId = s("id").and_then(|x| x.parse().ok()).ok_or_else(|| bad("id"))?;
        let channel_id: ChannelId = s("channel_id").and_then(|x| x.parse().ok()).ok_or_else(|| bad("channel_id"))?;
        let upload_date = s("upload_date")
            .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
            .map(|d| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]));
        let (original_audio, dubs) = audio_tracks(v);
        Ok(VideoInfo {
            title: s("title").unwrap_or("").to_owned(),
            description: s("description").unwrap_or("").to_owned(),
            channel_name: s("channel").or_else(|| s("uploader")).unwrap_or("").to_owned(),
            channel_handle: s("uploader_id").filter(|h| h.starts_with('@')).map(str::to_owned),
            upload_date,
            duration_seconds: v.get("duration").and_then(Value::as_f64).map(|d| d.round() as u64),
            availability: Availability::from_ytdlp(s("availability")),
            kind: kind_of(v),
            live_now: matches!(s("live_status"), Some("is_live" | "is_upcoming" | "post_live")),
            language: s("language").map(str::to_owned),
            comment_count: v.get("comment_count").and_then(Value::as_u64),
            tags: v
                .get("tags")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default(),
            manual_subs: tracks(v.get("subtitles")),
            auto_subs: tracks(v.get("automatic_captions")),
            original_audio,
            dubs,
            id,
            channel_id,
        })
    }

    /// Automatic-caption languages in the video's OWN language — never YouTube's machine translations
    /// (there can be a hundred of those). Shape-based, in order:
    /// 1. tracks named `<lang>-orig` (YouTube's marker for the original-language captions);
    /// 2. else the track matching the declared `language`;
    /// 3. else, when there is exactly one automatic track, that one;
    /// 4. else none (the caller logs it; nothing is guessed).
    pub fn original_auto_caption_langs(&self) -> Vec<String> {
        let orig: Vec<String> = self.auto_subs.iter().filter(|t| t.lang.ends_with("-orig")).map(|t| t.lang.clone()).collect();
        if !orig.is_empty() {
            return orig;
        }
        if let Some(lang) = &self.language
            && let Some(t) = self.auto_subs.iter().find(|t| &t.lang == lang)
        {
            return vec![t.lang.clone()];
        }
        if let [only] = self.auto_subs.as_slice() {
            return vec![only.lang.clone()];
        }
        Vec::new()
    }
}

/// The original audio language and the dubs, from the audio-only formats. yt-dlp gives the original
/// `language_preference` 10 and an audio description a `-desc` language. Who made a dub YouTube says in the
/// stream URL's `xtags` (`acont=dubbed` people, `acont=dubbed-auto` its AI, also `original`, `descriptive`),
/// present on every copy; the HLS copies' track names ("… - dubbed-auto") are read too, as a fallback.
fn audio_tracks(v: &Value) -> (Option<String>, Vec<AudioDub>) {
    let mut original = None;
    let mut dubs: Vec<AudioDub> = Vec::new();
    for f in v.get("formats").and_then(Value::as_array).into_iter().flatten() {
        let s = |k: &str| f.get(k).and_then(Value::as_str);
        let audio = s("acodec").is_some_and(|c| c != "none") && s("vcodec").is_none_or(|c| c == "none");
        let Some(lang) = s("language").filter(|_| audio) else { continue };
        if f.get("language_preference").and_then(Value::as_i64) == Some(10) {
            original.get_or_insert_with(|| lang.to_owned());
            continue;
        }
        let note = s("format_note").unwrap_or("").to_ascii_lowercase();
        let acont = s("url").and_then(audio_content);
        if acont.as_deref() == Some("original") {
            original.get_or_insert_with(|| lang.to_owned());
            continue;
        }
        let note = match &acont {
            Some(a) => format!("{note} {a}"),
            None => note,
        };
        let said = if note.contains("dubbed-auto") {
            Some(true)
        } else if note.contains("dubbed") {
            Some(false)
        } else {
            None
        };
        let descriptive = lang.ends_with("-desc") || note.contains("descriptive");
        match dubs.iter_mut().find(|d| d.lang == lang) {
            // People's work wins if any copy says so; an unlabelled copy changes nothing.
            Some(d) => {
                d.auto = match (d.auto, said) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (a, None) => a,
                    (_, b) => b,
                };
                d.descriptive |= descriptive;
            }
            None => dubs.push(AudioDub { lang: lang.to_owned(), auto: said, descriptive }),
        }
    }
    if let Some(o) = &original {
        dubs.retain(|d| &d.lang != o);
    }
    (original, dubs)
}

/// The `acont` of a googlevideo URL's `xtags` (`?xtags=acont%3Ddubbed%3Alang%3Des`, or `/xtags/…/` in manifest
/// URLs), lower-cased.
fn audio_content(url: &str) -> Option<String> {
    let at = url.find("xtags=").map(|i| i + 6).or_else(|| url.find("/xtags/").map(|i| i + 7))?;
    let raw = &url[at..];
    let raw = &raw[..raw.find(['&', '/', '?', '#']).unwrap_or(raw.len())];
    let tags = percent_decode(raw);
    tags.split(':').find_map(|kv| kv.strip_prefix("acont=")).map(str::to_ascii_lowercase)
}

/// `%3D` → `=`, enough for xtags (ASCII only; anything malformed is kept as it is).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn tracks(v: Option<&Value>) -> Vec<SubTrack> {
    let Some(map) = v.and_then(Value::as_object) else { return Vec::new() };
    let mut out: Vec<SubTrack> = map
        .iter()
        .map(|(lang, fmts)| SubTrack {
            lang: lang.clone(),
            formats: fmts
                .as_array()
                .map(|a| a.iter().filter_map(|f| f.get("ext").and_then(Value::as_str)).map(str::to_owned).collect())
                .unwrap_or_default(),
        })
        .collect();
    out.sort_by(|a, b| a.lang.cmp(&b.lang));
    out
}

/// Short / live / video, from yt-dlp's `media_type` (`short`, `livestream`, `video`) with `live_status`
/// and the URL shape as fallbacks for older yt-dlp output.
pub(crate) fn kind_of(v: &Value) -> VideoKind {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    match s("media_type") {
        "short" => return VideoKind::Short,
        "livestream" => return VideoKind::Live,
        _ => {}
    }
    if matches!(s("live_status"), "was_live" | "is_live" | "post_live" | "is_upcoming") {
        return VideoKind::Live;
    }
    if s("webpage_url").contains("/shorts/") || s("original_url").contains("/shorts/") {
        return VideoKind::Short;
    }
    VideoKind::Video
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Shaped after real `yt-dlp -J` output (2026.10.21), trimmed to the fields read here.
    pub(crate) fn fixture() -> Value {
        serde_json::json!({
            "id": "jNQXAC9IVRw",
            "title": "Me at the zoo",
            "description": "The first video.",
            "channel": "jawed",
            "channel_id": "UC4QobU6STFB0P71PMvOGN5A",
            "uploader_id": "@jawed",
            "upload_date": "20050424",
            "duration": 19,
            "availability": "public",
            "live_status": "not_live",
            "media_type": "video",
            "language": null,
            "tags": ["zoo"],
            "subtitles": {
                "en": [{"ext": "json3"}, {"ext": "srv3"}, {"ext": "vtt"}],
                "live_chat": [{"ext": "json"}]
            },
            "automatic_captions": {
                "fr-orig": [{"ext": "json3"}, {"ext": "vtt"}],
                "fr": [{"ext": "json3"}],
                "en": [{"ext": "json3"}],
                "de": [{"ext": "json3"}],
                "pt": [{"ext": "json3"}]
            },
            // Audio as yt-dlp 2026.10 lists it: HLS copies carry YouTube's track names, DASH ones do not.
            "formats": [
                {"format_id": "233-20", "language": "en-US", "language_preference": 10, "acodec": "mp4a", "vcodec": "none", "format_note": "American English - original (original)"},
                {"format_id": "251-20", "language": "en-US", "language_preference": 10, "acodec": "opus", "vcodec": "none", "format_note": "English (US) original (default), medium"},
                {"format_id": "233-3", "language": "es-US", "acodec": "mp4a", "vcodec": "none", "format_note": "es-US - dubbed-auto"},
                {"format_id": "251-12", "language": "es-US", "language_preference": -1, "acodec": "opus", "vcodec": "none", "format_note": "Spanish (US), medium"},
                {"format_id": "233-4", "language": "fr-FR", "acodec": "mp4a", "vcodec": "none", "format_note": "Français (France) - dubbed"},
                {"format_id": "251-1", "language": "fr-FR", "language_preference": -1, "acodec": "opus", "vcodec": "none", "format_note": "French (FR), medium"},
                {"format_id": "251-7", "language": "de", "language_preference": -1, "acodec": "opus", "vcodec": "none", "format_note": "German, medium"},
                // Every stream URL says who made the track (`xtags`), the HLS names or not.
                {"format_id": "251-8", "language": "it", "language_preference": -1, "acodec": "opus", "vcodec": "none", "format_note": "Italian, medium",
                 "url": "https://rr1.googlevideo.com/videoplayback?expire=1&xtags=acont%3Ddubbed-auto%3Alang%3Dit&itag=251"},
                {"format_id": "140-5", "language": "ja", "language_preference": -1, "acodec": "mp4a", "vcodec": "none", "format_note": "Japanese, medium",
                 "url": "https://rr1.googlevideo.com/videoplayback/id/x/xtags/acont%3Ddubbed%3Alang%3Dja/itag/140"},
                {"format_id": "251-9", "language": "en-desc", "language_preference": -10, "acodec": "opus", "vcodec": "none", "format_note": "English descriptive, medium"},
                {"format_id": "137", "language": "en-US", "acodec": "none", "vcodec": "avc1", "format_note": "1080p"}
            ]
        })
    }

    #[test]
    fn tells_dubs_by_people_from_youtubes_ai() {
        let i = VideoInfo::from_json(&fixture()).expect("valid");
        assert_eq!(i.original_audio.as_deref(), Some("en-US"));
        let d: Vec<(&str, Option<bool>, bool)> = i.dubs.iter().map(|d| (d.lang.as_str(), d.auto, d.descriptive)).collect();
        assert_eq!(
            d,
            [
                ("es-US", Some(true), false),
                ("fr-FR", Some(false), false),
                ("de", None, false),
                ("it", Some(true), false),
                ("ja", Some(false), false),
                ("en-desc", None, true)
            ]
        );
        assert_eq!(audio_content("https://x/videoplayback?xtags=acont%3Doriginal%3Alang%3Den-US&a=1").as_deref(), Some("original"));
        assert_eq!(audio_content("https://x/videoplayback?itag=251"), None);
    }

    #[test]
    fn reads_the_fixture() {
        let i = VideoInfo::from_json(&fixture()).expect("valid");
        assert_eq!(i.id.as_str(), "jNQXAC9IVRw");
        assert_eq!(i.upload_date.as_deref(), Some("2005-04-24"));
        assert_eq!(i.channel_handle.as_deref(), Some("@jawed"));
        assert_eq!(i.kind, VideoKind::Video);
        assert!(!i.live_now);
        assert_eq!(i.availability, Availability::Public);
        assert_eq!(i.manual_subs.iter().map(|t| t.lang.as_str()).collect::<Vec<_>>(), ["en", "live_chat"]);
        assert_eq!(i.original_auto_caption_langs(), ["fr-orig"]);
    }

    #[test]
    fn original_language_fallbacks() {
        let mut j = fixture();
        j["automatic_captions"] = serde_json::json!({"en": [], "de": []});
        assert!(VideoInfo::from_json(&j).expect("ok").original_auto_caption_langs().is_empty(), "two, no hint: none");
        j["language"] = "de".into();
        assert_eq!(VideoInfo::from_json(&j).expect("ok").original_auto_caption_langs(), ["de"]);
        j["language"] = Value::Null;
        j["automatic_captions"] = serde_json::json!({"en": []});
        assert_eq!(VideoInfo::from_json(&j).expect("ok").original_auto_caption_langs(), ["en"]);
    }

    #[test]
    fn kinds_and_bad_ids() {
        let mut j = fixture();
        j["media_type"] = "short".into();
        assert_eq!(kind_of(&j), VideoKind::Short);
        j["media_type"] = Value::Null;
        j["live_status"] = "was_live".into();
        assert_eq!(kind_of(&j), VideoKind::Live);
        j["id"] = "bad".into();
        assert!(matches!(VideoInfo::from_json(&j), Err(YtError::BadOutput(_))));
    }
}

//! TubeArchivist documents → tubekeep's shapes. Pure functions, one per kind of thing; nothing here touches the
//! disk or the network. Field names are TA's Elasticsearch mapping (`appsettings/index_mapping.json`, v0.5).

use serde_json::{Map, Value, json};
use tubekeep_core::watch::SbCategory;
use tubekeep_core::{Keep, Limit, Limits, Settings};
use tubekeep_net::{Segment, Votes};
use tubekeep_store::{SubKind, Subscription};

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// A TA date: unix seconds (int, float or a numeric string), `YYYY-MM-DD`, or an ISO date-time.
/// Returns unix seconds (midnight UTC for a bare date) and whether a time of day was known.
pub fn ta_time(v: Option<&Value>) -> Option<(i64, bool)> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).map(|t| (t, true)),
        Value::String(t) => {
            if let Ok(f) = t.parse::<f64>() {
                return Some((f as i64, true));
            }
            if t.len() == 10 {
                let d: jiff::civil::Date = t.parse().ok()?;
                return d.to_zoned(jiff::tz::TimeZone::UTC).ok().map(|z| (z.timestamp().as_second(), false));
            }
            if let Ok(ts) = t.parse::<jiff::Timestamp>() {
                return Some((ts.as_second(), true));
            }
            if let Ok(dt) = t.parse::<jiff::civil::DateTime>() {
                return dt.to_zoned(jiff::tz::TimeZone::UTC).ok().map(|z| (z.timestamp().as_second(), true));
            }
            let d: jiff::civil::Date = t.get(..10)?.parse().ok()?;
            d.to_zoned(jiff::tz::TimeZone::UTC).ok().map(|z| (z.timestamp().as_second(), false))
        }
        _ => None,
    }
}

/// Unix seconds → RFC 3339 (UTC).
pub fn rfc3339(t: i64) -> String {
    jiff::Timestamp::from_second(t).map(|t| t.to_string()).unwrap_or_default()
}

fn yyyymmdd(t: i64) -> Option<String> {
    jiff::Timestamp::from_second(t).ok().map(|t| t.strftime("%Y%m%d").to_string())
}

/// TA's `vid_type` (`videos`, `shorts`, `streams`) as yt-dlp's `media_type`.
fn media_type(vid_type: Option<&str>) -> &'static str {
    match vid_type {
        Some("shorts") => "short",
        Some("streams") => "livestream",
        _ => "video",
    }
}

/// An `info.json` built from what TA kept about a video. It is marked `_tubekeep_source: "tubearchivist"`:
/// a refresh replaces it with yt-dlp's real one (and keeps this one as the dated snapshot). TA never stored
/// formats, so only the downloaded file's streams are described.
pub fn info_json(video: &Value) -> Option<Value> {
    let id = s(video, "youtube_id")?;
    let channel = video.get("channel").cloned().unwrap_or(Value::Null);
    let channel_id = s(&channel, "channel_id")?;
    let mut o = Map::new();
    o.insert("id".into(), json!(id));
    o.insert("_tubekeep_source".into(), json!("tubearchivist"));
    o.insert("title".into(), json!(s(video, "title").unwrap_or("")));
    o.insert("description".into(), json!(s(video, "description").unwrap_or("")));
    o.insert("webpage_url".into(), json!(format!("https://www.youtube.com/watch?v={id}")));
    o.insert("channel_id".into(), json!(channel_id));
    o.insert("channel_url".into(), json!(format!("https://www.youtube.com/channel/{channel_id}")));
    let name = s(&channel, "channel_name").unwrap_or("");
    o.insert("channel".into(), json!(name));
    o.insert("uploader".into(), json!(name));
    if let Some(n) = channel.get("channel_subs").and_then(Value::as_u64) {
        o.insert("channel_follower_count".into(), json!(n));
    }
    if let Some((t, with_time)) = ta_time(video.get("published")) {
        if let Some(d) = yyyymmdd(t) {
            o.insert("upload_date".into(), json!(d));
        }
        if with_time {
            o.insert("timestamp".into(), json!(t));
        }
    }
    if let Some(d) = video.pointer("/player/duration").and_then(Value::as_f64) {
        o.insert("duration".into(), json!(d));
    }
    let mt = media_type(s(video, "vid_type"));
    o.insert("media_type".into(), json!(mt));
    if mt == "livestream" {
        o.insert("was_live".into(), json!(true));
        o.insert("live_status".into(), json!("was_live"));
    } else {
        o.insert("live_status".into(), json!("not_live"));
    }
    let stat = |k: &str| video.pointer(&format!("/stats/{k}")).and_then(Value::as_u64);
    if let Some(n) = stat("view_count") {
        o.insert("view_count".into(), json!(n));
    }
    if let Some(n) = stat("like_count") {
        o.insert("like_count".into(), json!(n));
    }
    if let Some(n) = video.get("comment_count").and_then(Value::as_u64) {
        o.insert("comment_count".into(), json!(n));
    }
    let strings = |k: &str| -> Vec<Value> {
        match video.get(k) {
            Some(Value::Array(a)) => a.iter().filter(|x| x.is_string()).cloned().collect(),
            Some(Value::String(t)) if !t.is_empty() => vec![json!(t)],
            _ => Vec::new(),
        }
    };
    o.insert("tags".into(), Value::Array(strings("tags")));
    o.insert("categories".into(), Value::Array(strings("category")));
    if let Some(Value::Array(ch)) = video.get("chapters")
        && !ch.is_empty()
    {
        let chapters: Vec<Value> = ch
            .iter()
            .map(|c| json!({"start_time": c.get("start_time"), "end_time": c.get("end_time"), "title": s(c, "title").unwrap_or("")}))
            .collect();
        o.insert("chapters".into(), Value::Array(chapters));
    }
    if let Some(u) = s(video, "vid_thumb_url") {
        o.insert("thumbnail".into(), json!(u));
    }
    // The file on disk: TA's ffprobe of it.
    if let Some(Value::Array(streams)) = video.get("streams") {
        let of = |t: &str| streams.iter().find(|x| s(x, "type") == Some(t));
        if let Some(v) = of("video") {
            o.insert("vcodec".into(), json!(s(v, "codec").unwrap_or("none")));
            for k in ["width", "height"] {
                if let Some(n) = v.get(k).and_then(Value::as_u64) {
                    o.insert(k.into(), json!(n));
                }
            }
        }
        if let Some(a) = of("audio") {
            o.insert("acodec".into(), json!(s(a, "codec").unwrap_or("none")));
        }
    }
    if let Some(n) = video.get("media_size").and_then(Value::as_u64) {
        o.insert("filesize".into(), json!(n));
    }
    // Subtitles as yt-dlp lists them (what was on offer is unknown: what TA downloaded is what is listed).
    let mut manual = Map::new();
    let mut auto = Map::new();
    for t in video.get("subtitles").and_then(Value::as_array).into_iter().flatten() {
        let Some(lang) = s(t, "lang") else { continue };
        let entry = json!([{"ext": s(t, "ext").unwrap_or("vtt"), "url": s(t, "url").unwrap_or(""), "name": s(t, "name").unwrap_or("")}]);
        if s(t, "source") == Some("auto") {
            auto.insert(lang.into(), entry)
        } else {
            manual.insert(lang.into(), entry)
        };
    }
    o.insert("subtitles".into(), Value::Object(manual));
    o.insert("automatic_captions".into(), Value::Object(auto));
    Some(Value::Object(o))
}

/// One subtitle track TA downloaded: its file (relative to TA's media folder), language, and whether
/// it was an automatic caption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaTrack {
    pub media_url: String,
    pub lang: String,
    pub auto: bool,
}

pub fn tracks(video: &Value) -> Vec<TaTrack> {
    video
        .get("subtitles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(TaTrack { media_url: s(t, "media_url")?.to_owned(), lang: s(t, "lang")?.to_owned(), auto: s(t, "source") == Some("auto") })
        })
        .collect()
}

/// TA's comment document → yt-dlp's comment objects (`parent` is `root` or the parent's id in both).
pub fn comments(doc: &Value) -> Vec<Value> {
    doc.get("comment_comments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| {
            let mut o = Map::new();
            let mut put = |to: &str, from: &str| {
                if let Some(v) = c.get(from).filter(|v| !v.is_null()) {
                    o.insert(to.into(), v.clone());
                }
            };
            put("id", "comment_id");
            put("text", "comment_text");
            put("timestamp", "comment_timestamp");
            put("_time_text", "comment_time_text");
            put("like_count", "comment_likecount");
            put("is_favorited", "comment_is_favorited");
            put("author", "comment_author");
            put("author_id", "comment_author_id");
            put("author_thumbnail", "comment_author_thumbnail");
            put("author_is_uploader", "comment_author_is_uploader");
            put("parent", "comment_parent");
            o.entry("parent").or_insert_with(|| json!("root"));
            Value::Object(o)
        })
        .collect()
}

/// SponsorBlock as TA last fetched it: `None` when TA never asked; an empty list when it asked and there
/// were none. Categories tubekeep does not know are dropped, as in the live client.
pub fn segments(video: &Value) -> Option<(Option<i64>, Vec<Segment>)> {
    let sb = video.get("sponsorblock").filter(|v| v.is_object())?;
    let at = ta_time(sb.get("last_refresh")).map(|(t, _)| t);
    let list = sb
        .get("segments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let category = SbCategory::from_api(s(x, "category")?)?;
            let range = x.get("segment")?.as_array()?;
            let start_s = range.first()?.as_f64()?;
            let end_s = range.get(1).and_then(Value::as_f64).unwrap_or(start_s);
            Some(Segment {
                uuid: s(x, "UUID").unwrap_or("").to_owned(),
                category,
                start_s,
                end_s,
                votes: x.get("votes").and_then(Value::as_i64).unwrap_or(0),
                locked: x.get("locked").and_then(Value::as_i64).unwrap_or(0) != 0,
            })
        })
        .collect();
    Some((at, list))
}

/// Return YouTube Dislike numbers as TA kept them (`stats.dislike_count`, `stats.average_rating`).
pub fn votes(video: &Value) -> Option<Votes> {
    let dislikes = video.pointer("/stats/dislike_count").and_then(Value::as_u64)?;
    Some(Votes {
        likes: video.pointer("/stats/like_count").and_then(Value::as_u64).unwrap_or(0),
        dislikes,
        rating: video.pointer("/stats/average_rating").and_then(Value::as_f64).unwrap_or(0.0),
    })
}

/// TA's `*_size` numbers: 0 = off.
fn limit(v: Option<&Value>) -> Option<Limit> {
    let n = v?.as_u64()?;
    Some(if n == 0 { Limit::Off } else { Limit::Last(u32::try_from(n).unwrap_or(u32::MAX)) })
}

/// Subscribed channels (with their own sizes from `channel_overwrites`) and subscribed playlists.
pub fn subscriptions(channels: &[Value], playlists: &[Value], added_at: &str) -> Vec<Subscription> {
    let base = |id: &str, kind, name: &str, limits| Subscription {
        id: id.to_owned(),
        kind,
        name: name.to_owned(),
        keep: Keep::Archive,
        limits,
        active: true,
        added_at: added_at.to_owned(),
        added_by: Some("TubeArchivist import".into()),
        scanned_at: None,
        last_added: 0,
        last_error: None,
    };
    let mut out = Vec::new();
    for c in channels.iter().filter(|c| c.get("channel_subscribed") == Some(&json!(true))) {
        let Some(id) = s(c, "channel_id") else { continue };
        let ow = c.get("channel_overwrites");
        let lim = |k: &str| limit(ow.and_then(|o| o.get(k)));
        let limits = Limits {
            videos: lim("subscriptions_channel_size"),
            shorts: lim("subscriptions_shorts_channel_size"),
            streams: lim("subscriptions_live_channel_size"),
            playlist: None,
            audio_only: false,
        };
        out.push(base(id, SubKind::Channel, s(c, "channel_name").unwrap_or(id), limits));
    }
    for p in playlists.iter().filter(|p| p.get("playlist_subscribed") == Some(&json!(true))) {
        let Some(id) = s(p, "playlist_id") else { continue };
        out.push(base(id, SubKind::Playlist, s(p, "playlist_name").unwrap_or(id), Limits::default()));
    }
    out
}

/// The parts of TA's `appsettings` that have a tubekeep equivalent, applied to `settings`. Returns one line
/// per change and one per TA setting that was not carried over (and why).
/// Whether an http(s) URL names this machine's loopback (`localhost`, `127.x`, `[::1]`).
fn loopback(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("");
    let host = if host.starts_with('[') { host.split(']').next().map_or("", |h| &h[1..]) } else { host.split(':').next().unwrap_or("") };
    host.eq_ignore_ascii_case("localhost") || host.starts_with("127.") || host == "::1"
}

pub fn settings(app: &Value, settings: &mut Settings) -> Vec<String> {
    let mut said = Vec::new();
    let mut note = |t: String| said.push(t);
    let sub = |k: &str| app.pointer(&format!("/subscriptions/{k}"));
    let dl = |k: &str| app.pointer(&format!("/downloads/{k}"));
    let mut set_limit = |name: &str, slot: &mut Limit, v: Option<&Value>| {
        if let Some(l) = limit(v)
            && *slot != l
        {
            note(format!("subscriptions.{name}: {slot} → {l} (TA)"));
            *slot = l;
        }
    };
    let subs = &mut settings.subscriptions;
    set_limit("videos", &mut subs.videos, sub("channel_size"));
    set_limit("shorts", &mut subs.shorts, sub("shorts_channel_size"));
    set_limit("streams", &mut subs.streams, sub("live_channel_size"));
    set_limit("playlist", &mut subs.playlist, sub("playlist_size"));
    if sub("auto_start") == Some(&json!(false)) && subs.auto_start {
        note(
            "subscriptions.auto_start stays on: TA starts downloads from its own download schedule, \
              tubekeep has none (a scan's finds would never download); turn it off in Settings to queue only"
                .into(),
        );
    }
    let d = &mut settings.downloads;
    if let Some(f) = dl("format").and_then(Value::as_str).filter(|f| !f.is_empty())
        && d.format != f
    {
        note(format!("downloads.format: {} → {f} (TA)", d.format));
        d.format = f.to_owned();
    }
    if let Some(f) = dl("format_sort").and_then(Value::as_str).filter(|f| !f.is_empty())
        && d.format_sort != f
    {
        note(format!("downloads.format_sort: → {f} (TA)"));
        d.format_sort = f.to_owned();
    }
    if let Some(n) = dl("autodelete_days").and_then(Value::as_u64).filter(|n| *n > 0) {
        note(format!(
            "not carried over: TA autodelete_days {n} — in tubekeep, deleting after watching is per video \
             (Watch later); imported videos are kept as Archive"
        ));
    }
    if let Some(n) = dl("sleep_interval").and_then(Value::as_u64) {
        let n = u32::try_from(n.min(3600)).unwrap_or(3600);
        if d.pause_seconds != n {
            note(format!("downloads.pause_seconds: {} → {n} (TA sleep_interval)", d.pause_seconds));
            d.pause_seconds = n;
        }
    }
    let kib = |k: &str| dl(k).and_then(Value::as_u64).filter(|n| *n > 0).and_then(|n| u32::try_from(n).ok());
    if let Some(n) = kib("throttledratelimit") {
        note(format!("downloads.throttled_rate_kib: → {n} (TA throttledratelimit)"));
        d.throttled_rate_kib = Some(n);
    }
    if let Some(n) = kib("limit_speed") {
        note(format!("downloads.rate_limit_kib: → {n} (TA limit_speed)"));
        d.rate_limit_kib = Some(n);
    }
    if let Some(u) = dl("pot_provider_url").and_then(Value::as_str).filter(|u| u.starts_with("http"))
        && d.pot_provider_url.as_deref() != Some(u)
    {
        // A provider on TA's own loopback ran beside TA (a sidecar sharing its network); it does not come along,
        // and inside tubekeep's container that address answers nothing. The browser broker takes its place.
        if loopback(u) {
            note(format!(
                "downloads.pot_provider_url: {u} (TA) not carried over: a sidecar of TA's; the tubekeep extension makes PO tokens instead"
            ));
        } else {
            note(format!("downloads.pot_provider_url: → {u} (TA)"));
            d.pot_provider_url = Some(u.to_owned());
        }
    }
    // Not carried over: different models in tubekeep.
    // TA's subtitle languages (it fetched only those, written by people or automatic) become both lists: the
    // subtitles by people kept, and the automatic captions where no person wrote one.
    if let Some(langs) = dl("subtitle").and_then(Value::as_str).filter(|l| !l.trim().is_empty()) {
        let list: Vec<String> = langs.split(',').map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
        if d.auto_caption_langs != list || d.subtitle_langs != list {
            note(format!("downloads.subtitle_langs and auto_caption_langs: → {} (TA's subtitle languages)", list.join(", ")));
            d.subtitle_langs.clone_from(&list);
            d.auto_caption_langs = list;
        }
    }
    if let Some(c) = dl("comment_max").and_then(Value::as_str).filter(|c| !c.is_empty()) {
        note(format!(
            "not carried over: TA comment_max \"{c}\" — tubekeep's limits are downloads.comments.max ({}) and a deeper \
             pass later (docs/COMMENTS.md)",
            d.comments.max
        ));
    }
    said
}

/// A TA playlist document: `Ok(playlist)` for a YouTube one (entries in TA's `idx` order), `Err` with the
/// same playlist for one of TA's custom playlists (they become a user's own).
pub fn playlist(doc: &Value, now: &str) -> Option<Result<tubekeep_core::Playlist, tubekeep_core::Playlist>> {
    let str_of = |k: &str| doc.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    let id = str_of("playlist_id")?;
    let mut raw: Vec<&Value> = doc.get("playlist_entries").and_then(Value::as_array).into_iter().flatten().collect();
    raw.sort_by_key(|e| e.get("idx").and_then(Value::as_i64).unwrap_or(i64::MAX));
    let entries = raw
        .into_iter()
        .filter_map(|e| {
            let id = e.get("youtube_id")?.as_str()?.to_owned();
            Some(tubekeep_core::PlaylistEntry {
                id,
                title: e.get("title").and_then(Value::as_str).unwrap_or("").to_owned(),
                channel_name: e.get("uploader").and_then(Value::as_str).map(str::to_owned),
            })
        })
        .collect();
    let p = tubekeep_core::Playlist {
        title: str_of("playlist_name").unwrap_or_else(|| id.clone()),
        channel_id: str_of("playlist_channel_id"),
        channel_name: str_of("playlist_channel"),
        description: str_of("playlist_description").unwrap_or_default(),
        entries,
        fetched_at: ta_time(doc.get("playlist_last_refresh")).map_or_else(|| now.to_owned(), |(t, _)| rfc3339(t)),
        source: "tubearchivist".into(),
        id,
    };
    Some(if doc.get("playlist_type").and_then(Value::as_str) == Some("custom") { Err(p) } else { Ok(p) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video() -> Value {
        json!({
            "youtube_id": "jNQXAC9IVRw", "title": "Me at the zoo", "description": "elephants",
            "channel": {"channel_id": "UC4QobU6STFB0P71PMvOGN5A", "channel_name": "jawed", "channel_subs": 5000},
            "published": 1_114_000_000, "date_downloaded": 1_700_000_000, "vid_type": "videos",
            "player": {"duration": 19, "watched": true, "watched_date": 1_700_000_100},
            "stats": {"view_count": 300, "like_count": 20, "dislike_count": 2, "average_rating": 4.5},
            "tags": ["zoo"], "category": ["Film & Animation"], "media_size": 1000,
            "media_url": "UC4QobU6STFB0P71PMvOGN5A/jNQXAC9IVRw.mp4",
            "streams": [{"type": "video", "codec": "av1", "width": 320, "height": 240}, {"type": "audio", "codec": "opus"}],
            "subtitles": [
                {"lang": "en", "ext": "vtt", "source": "user", "media_url": "UC4QobU6STFB0P71PMvOGN5A/jNQXAC9IVRw.en.vtt"},
                {"lang": "de", "ext": "vtt", "source": "auto", "media_url": "UC4QobU6STFB0P71PMvOGN5A/jNQXAC9IVRw.de.vtt"}
            ],
            "sponsorblock": {"last_refresh": 1_700_000_000, "is_enabled": true, "segments": [
                {"UUID": "u1", "category": "sponsor", "segment": [1.0, 4.5], "votes": 3, "locked": 1},
                {"UUID": "u2", "category": "not_a_category", "segment": [5.0, 6.0]}
            ]}
        })
    }

    #[test]
    fn a_video_becomes_an_info_json_tubekeep_reads() {
        let j = info_json(&video()).expect("info");
        let info = tubekeep_ytdlp::VideoInfo::from_json(&j).expect("readable");
        assert_eq!(info.title, "Me at the zoo");
        assert_eq!(info.channel_name, "jawed");
        assert_eq!(info.upload_date.as_deref(), Some("2005-04-20"));
        assert_eq!(info.duration_seconds, Some(19));
        assert_eq!(info.tags, ["zoo"]);
        assert_eq!(j["_tubekeep_source"], "tubearchivist");
        assert_eq!((j["vcodec"].as_str(), j["acodec"].as_str(), j["height"].as_u64()), (Some("av1"), Some("opus"), Some(240)));
        assert!(j["automatic_captions"].get("de").is_some() && j["subtitles"].get("en").is_some());
        let tr = tracks(&video());
        assert_eq!(tr.iter().filter(|t| t.auto).map(|t| t.lang.as_str()).collect::<Vec<_>>(), ["de"]);
    }

    #[test]
    fn dates_come_in_three_shapes() {
        assert_eq!(ta_time(Some(&json!(86_400))), Some((86_400, true)));
        assert_eq!(ta_time(Some(&json!("1970-01-02"))), Some((86_400, false)));
        assert_eq!(ta_time(Some(&json!("1970-01-02T00:00:10"))), Some((86_410, true)));
        assert_eq!(ta_time(Some(&json!("1970-01-02T00:00:10+00:00"))), Some((86_410, true)));
        assert_eq!(ta_time(Some(&json!("soon"))), None);
        let mut v = video();
        v["published"] = json!("2021-03-04");
        let j = info_json(&v).expect("info");
        assert_eq!((j["upload_date"].as_str(), j.get("timestamp")), (Some("20210304"), None));
    }

    #[test]
    fn streams_and_shorts_keep_their_kind() {
        let mut v = video();
        v["vid_type"] = json!("streams");
        let info = tubekeep_ytdlp::VideoInfo::from_json(&info_json(&v).expect("info")).expect("readable");
        assert_eq!(info.kind, tubekeep_core::VideoKind::Live);
        assert!(!info.live_now, "a finished stream is downloadable, not live");
        v["vid_type"] = json!("shorts");
        let info = tubekeep_ytdlp::VideoInfo::from_json(&info_json(&v).expect("info")).expect("readable");
        assert_eq!(info.kind, tubekeep_core::VideoKind::Short);
    }

    #[test]
    fn comments_segments_and_votes() {
        let doc = json!({"youtube_id": "jNQXAC9IVRw", "comment_comments": [
            {"comment_id": "a", "comment_text": "first", "comment_timestamp": 1, "comment_likecount": 5, "comment_author": "x", "comment_parent": "root"},
            {"comment_id": "a.b", "comment_text": "reply", "comment_timestamp": 2, "comment_author": "y", "comment_parent": "a"}
        ]});
        let c = comments(&doc);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0]["id"].as_str(), c[0]["parent"].as_str(), c[0]["like_count"].as_u64()), (Some("a"), Some("root"), Some(5)));
        assert_eq!(c[1]["parent"], "a");
        let shown = tubekeep_files::player::comments(&Value::Array(c));
        assert_eq!((shown[0].parent.as_deref(), shown[1].parent.as_deref()), (None, Some("a")), "the player reads the threads");

        let (at, segs) = segments(&video()).expect("asked");
        assert_eq!(at, Some(1_700_000_000));
        assert_eq!(segs.len(), 1, "unknown categories are dropped");
        assert_eq!((segs[0].start_s, segs[0].end_s, segs[0].locked), (1.0, 4.5, true));
        let mut never = video();
        never.as_object_mut().expect("obj").remove("sponsorblock");
        assert!(segments(&never).is_none());
        assert_eq!(votes(&video()).map(|v| (v.likes, v.dislikes)), Some((20, 2)));
    }

    #[test]
    fn subscriptions_and_settings() {
        let channels = [
            json!({"channel_id": "UCa", "channel_name": "A", "channel_subscribed": true,
                   "channel_overwrites": {"subscriptions_channel_size": 0, "subscriptions_live_channel_size": 7}}),
            json!({"channel_id": "UCb", "channel_name": "B", "channel_subscribed": false}),
        ];
        let playlists = [json!({"playlist_id": "PLx", "playlist_name": "P", "playlist_subscribed": true})];
        let subs = subscriptions(&channels, &playlists, "2026-01-01T00:00:00Z");
        assert_eq!(subs.len(), 2);
        assert_eq!((subs[0].limits.videos, subs[0].limits.streams, subs[0].limits.shorts), (Some(Limit::Off), Some(Limit::Last(7)), None));
        assert_eq!(subs[1].kind, SubKind::Playlist);

        let app = json!({
            "subscriptions": {"channel_size": 500, "live_channel_size": 500, "shorts_channel_size": 0, "playlist_size": 50, "auto_start": false},
            "downloads": {"sleep_interval": 30, "throttledratelimit": 50, "limit_speed": null, "format": "bestvideo+bestaudio",
                          "subtitle": "es, en", "comment_max": "all,250,all,500"}
        });
        let mut st = Settings::default();
        let said = settings(&app, &mut st);
        assert_eq!(
            (st.subscriptions.videos, st.subscriptions.shorts, st.subscriptions.streams),
            (Limit::Last(500), Limit::Off, Limit::Last(500))
        );
        assert_eq!((st.downloads.pause_seconds, st.downloads.throttled_rate_kib, st.downloads.rate_limit_kib), (30, Some(50), None));
        assert_eq!(st.downloads.format, "bestvideo+bestaudio");
        assert!(st.subscriptions.auto_start);
        assert_eq!(st.downloads.auto_caption_langs, ["es", "en"], "TA's subtitle languages");
        assert_eq!(st.downloads.subtitle_langs, ["es", "en"], "TA fetched only those, by people too");
        assert!(said.iter().any(|l| l.contains("auto_start")) && said.iter().any(|l| l.contains("comment_max")));
        assert!(st.check().is_ok());
    }

    #[test]
    fn a_po_token_sidecar_on_loopback_stays_behind() {
        for (url, kept) in [
            ("http://127.0.0.1:4416", false),
            ("http://localhost:4416/", false),
            ("http://[::1]:4416", false),
            ("http://bgutil:4416", true),
            ("https://pot.example.org", true),
        ] {
            let mut st = Settings::default();
            let said = settings(&json!({"downloads": {"pot_provider_url": url}}), &mut st);
            assert_eq!(st.downloads.pot_provider_url.is_some(), kept, "{url}");
            assert!(said.iter().any(|l| l.contains("pot_provider_url")), "{url}: said why");
        }
    }
}

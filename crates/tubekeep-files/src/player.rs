//! What the player reads from a video's sidecars, shaped for it: chapters and the "most replayed" heatmap (from
//! `.info.json.zst`), comments (`.comments.json.zst`, yt-dlp's flat list) and the live chat replay
//! (`.live_chat.json.zst`, YouTube's own JSON lines). Everything is read on request; nothing here is indexed.
//!
//! Remote pictures (comment avatars, chat emoji images) are dropped on purpose: showing them would make every
//! viewer's browser call Google.

use crate::{FilesError, io_err};
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Chapter {
    pub start_s: f64,
    pub end_s: f64,
    pub title: String,
}

/// One slice of YouTube's "most replayed" curve; `value` is 0–1, relative to the most replayed slice.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeatPoint {
    pub start_s: f64,
    pub end_s: f64,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Timeline {
    pub chapters: Vec<Chapter>,
    pub heatmap: Vec<HeatPoint>,
}

fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64)
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// Chapters and heatmap out of an info.json; entries without numbers are skipped, both lists sorted.
pub fn timeline(info: &Value) -> Timeline {
    let list = |k: &str| info.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut chapters: Vec<Chapter> = list("chapters")
        .iter()
        .filter_map(|c| {
            let (start_s, end_s) = (f(c, "start_time")?, f(c, "end_time")?);
            Some(Chapter { start_s, end_s: end_s.max(start_s), title: s(c, "title").unwrap_or("").to_owned() })
        })
        .collect();
    chapters.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    let mut heatmap: Vec<HeatPoint> = list("heatmap")
        .iter()
        .filter_map(|h| Some(HeatPoint { start_s: f(h, "start_time")?, end_s: f(h, "end_time")?, value: f(h, "value")?.clamp(0.0, 1.0) }))
        .collect();
    heatmap.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    Timeline { chapters, heatmap }
}

/// One comment. `parent` is `None` for a top-level comment, else the id of the comment it answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comment {
    pub id: String,
    pub parent: Option<String>,
    pub author: String,
    pub text: String,
    pub likes: i64,
    /// Unix seconds (YouTube gives day precision at best).
    pub timestamp: Option<i64>,
    pub pinned: bool,
    /// The uploader hearted it.
    pub hearted: bool,
    pub by_uploader: bool,
    pub verified: bool,
}

/// yt-dlp's comment list, in its order (top comments first when it fetched them that way).
pub fn comments(list: &Value) -> Vec<Comment> {
    let b = |c: &Value, k: &str| c.get(k).and_then(Value::as_bool).unwrap_or(false);
    list.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    Some(Comment {
                        id: s(c, "id")?.to_owned(),
                        parent: s(c, "parent").filter(|p| *p != "root").map(str::to_owned),
                        author: s(c, "author").unwrap_or("").to_owned(),
                        text: s(c, "text").unwrap_or("").to_owned(),
                        likes: c.get("like_count").and_then(Value::as_i64).unwrap_or(0),
                        timestamp: c.get("timestamp").and_then(Value::as_i64),
                        pinned: b(c, "is_pinned"),
                        hearted: b(c, "is_favorited"),
                        by_uploader: b(c, "author_is_uploader"),
                        verified: b(c, "author_is_verified"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One live chat line, at `at_ms` into the video.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatMessage {
    pub at_ms: i64,
    pub author: String,
    pub text: String,
    /// What a paid message ("Super Chat") paid, as YouTube wrote it ("€5.00").
    pub paid: Option<String>,
    /// A membership event rather than a message.
    pub member: bool,
}

/// Text of YouTube's `{runs: [{text} | {emoji}]}` or `{simpleText}`. Standard emoji are their own character;
/// custom ones become their first shortcut (`:hand-pink-waving:`), never their remote image.
fn runs(v: Option<&Value>) -> String {
    let Some(v) = v else { return String::new() };
    if let Some(t) = s(v, "simpleText") {
        return t.to_owned();
    }
    let mut out = String::new();
    for r in v.get("runs").and_then(Value::as_array).into_iter().flatten() {
        if let Some(t) = s(r, "text") {
            out.push_str(t);
        } else if let Some(e) = r.get("emoji") {
            let custom = e.get("isCustomEmoji").and_then(Value::as_bool).unwrap_or(false);
            let short = e.get("shortcuts").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str);
            match (custom, s(e, "emojiId"), short) {
                (false, Some(id), _) => out.push_str(id),
                (_, _, Some(sc)) => out.push_str(sc),
                (_, Some(id), None) => out.push_str(id),
                _ => {}
            }
        }
    }
    out
}

/// The replay that yt-dlp saves for a stream: one JSON object per line. Lines it does not understand (polls,
/// banners, deleted-message markers) are skipped; the result is sorted by time.
pub fn live_chat(jsonl: &str) -> Vec<ChatMessage> {
    let mut out = Vec::new();
    for line in jsonl.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let Some(replay) = v.get("replayChatItemAction") else { continue };
        let at_ms = match replay.get("videoOffsetTimeMsec") {
            Some(Value::String(t)) => t.parse().ok(),
            Some(n) => n.as_i64(),
            None => None,
        };
        let Some(at_ms) = at_ms else { continue };
        for action in replay.get("actions").and_then(Value::as_array).into_iter().flatten() {
            let Some(item) = action.pointer("/addChatItemAction/item") else { continue };
            let author = |r: &Value| runs(r.get("authorName"));
            if let Some(r) = item.get("liveChatTextMessageRenderer") {
                out.push(ChatMessage { at_ms, author: author(r), text: runs(r.get("message")), paid: None, member: false });
            } else if let Some(r) = item.get("liveChatPaidMessageRenderer") {
                let paid = Some(runs(r.get("purchaseAmountText"))).filter(|p| !p.is_empty());
                out.push(ChatMessage { at_ms, author: author(r), text: runs(r.get("message")), paid, member: false });
            } else if let Some(r) = item.get("liveChatMembershipItemRenderer") {
                let text = [runs(r.get("headerPrimaryText")), runs(r.get("headerSubtext")), runs(r.get("message"))]
                    .into_iter()
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                out.push(ChatMessage { at_ms, author: author(r), text, paid: None, member: true });
            }
        }
    }
    out.sort_by_key(|m| m.at_ms);
    out
}

/// A zstd sidecar, decompressed; `Ok(None)` when the file does not exist.
pub fn read_zst(path: &Path) -> Result<Option<Vec<u8>>, FilesError> {
    match fs::File::open(path) {
        Ok(f) => zstd::decode_all(f).map(Some).map_err(io_err(path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(path)(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timeline_from_info_json() {
        // Shape from the real "Me at the zoo" info.json.
        let info = json!({
            "chapters": [{"start_time": 5, "end_time": 17, "title": "The cool thing"}, {"start_time": 0, "end_time": 5, "title": "Intro"}],
            "heatmap": [{"start_time": 0.0, "end_time": 0.19, "value": 1.0}, {"start_time": 0.19, "end_time": 0.38, "value": 0.84}, {"value": 2}]
        });
        let t = timeline(&info);
        assert_eq!(t.chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Intro", "The cool thing"]);
        assert_eq!(t.heatmap.len(), 2, "a slice without times is skipped");
        assert_eq!(timeline(&json!({})), Timeline::default());
    }

    #[test]
    fn comments_keep_threads_and_marks() {
        let list = json!([
            {"id": "a", "parent": "root", "author": "@zoo", "text": "first", "like_count": 5, "is_pinned": true, "is_favorited": true, "timestamp": 1607385600, "author_thumbnail": "https://yt3.ggpht.com/x"},
            {"id": "a.b", "parent": "a", "author": "@jawed", "text": "thanks", "author_is_uploader": true},
            {"parent": "root", "text": "no id: dropped"}
        ]);
        let c = comments(&list);
        assert_eq!(c.len(), 2);
        assert!(c[0].parent.is_none() && c[0].pinned && c[0].hearted && c[0].likes == 5);
        assert_eq!((c[1].parent.as_deref(), c[1].by_uploader), (Some("a"), true));
        assert!(!serde_json::to_string(&c).expect("json").contains("ggpht"), "no remote avatars");
    }

    #[test]
    fn live_chat_replay() {
        let line = |offset: &str, item: Value| {
            json!({"replayChatItemAction": {"actions": [{"addChatItemAction": {"item": item}}], "videoOffsetTimeMsec": offset}}).to_string()
        };
        let text = [
            line("9000", json!({"liveChatPaidMessageRenderer": {"authorName": {"simpleText": "Bo"}, "purchaseAmountText": {"simpleText": "€5.00"}, "message": {"runs": [{"text": "thanks"}]}}})),
            line("1500", json!({"liveChatTextMessageRenderer": {"authorName": {"simpleText": "Al"}, "message": {"runs": [
                {"text": "hi "}, {"emoji": {"emojiId": "👋", "shortcuts": [":wave:"]}}, {"text": " "},
                {"emoji": {"emojiId": "UCx/abc", "isCustomEmoji": true, "shortcuts": [":yt:"], "image": {"thumbnails": [{"url": "https://yt3.ggpht.com/e"}]}}}
            ]}}})),
            line("2000", json!({"liveChatViewerEngagementMessageRenderer": {}})),
            line("3000", json!({"liveChatMembershipItemRenderer": {"authorName": {"simpleText": "Cy"}, "headerSubtext": {"runs": [{"text": "Welcome to Members!"}]}}})),
            "not json".into(),
            String::new(),
        ]
        .join("\n");
        let m = live_chat(&text);
        assert_eq!(m.iter().map(|m| m.at_ms).collect::<Vec<_>>(), [1500, 3000, 9000], "sorted; unknown items skipped");
        assert_eq!(m[0].text, "hi 👋 :yt:");
        assert!(m[1].member && m[1].text == "Welcome to Members!");
        assert_eq!((m[2].paid.as_deref(), m[2].text.as_str()), (Some("€5.00"), "thanks"));
    }
}

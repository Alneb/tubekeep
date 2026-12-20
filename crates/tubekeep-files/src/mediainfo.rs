//! What a media file holds, for the watch page's "File" panel: its container, size and length, each stream's
//! codec (with resolution, frame rate, HDR, channels, language) and what was bundled inside (subtitles, cover,
//! attachments, chapters). Read with ffprobe from the file itself, so it stays true after the file updates
//! rewrite a file (docs/LAYOUT.md "Files brought in line").

use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct MediaInfo {
    /// The file's extension, lower case: `mkv`, `mp4`, `webm`, `m4a`, `opus`.
    pub container: String,
    pub size_bytes: u64,
    pub duration_s: f64,
    /// The whole file's average bit rate.
    pub bit_rate: Option<u64>,
    pub video: Vec<VideoStream>,
    pub audio: Vec<AudioStream>,
    pub subtitles: Vec<SubtitleStream>,
    /// A cover picture inside (MP4's attached picture or an MKV attachment).
    pub cover: bool,
    /// MKV attachments other than the cover: their file names (`info.json`).
    pub attachments: Vec<String>,
    pub chapters: usize,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct VideoStream {
    /// ffprobe's codec name (`av1`, `vp9`, `h264`) and profile (`Main`, `High`) when it gives one.
    pub codec: String,
    pub profile: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
    pub bit_rate: Option<u64>,
    /// `HDR10` (PQ) or `HLG` from the transfer characteristics; `None` for SDR.
    pub hdr: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct AudioStream {
    pub codec: String,
    pub channels: u32,
    pub sample_rate: Option<u32>,
    pub bit_rate: Option<u64>,
    pub language: Option<String>,
    /// Marked as the track players start with.
    pub default: bool,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SubtitleStream {
    pub codec: String,
    pub language: Option<String>,
}

/// Runs ffprobe on `path` (it reads only the headers, not the streams).
pub fn read(path: &Path) -> Result<MediaInfo, String> {
    let size_bytes = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_format", "-show_streams", "-show_chapters", "-of", "json"])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe could not run: {e}"))?;
    if !out.status.success() {
        return Err(format!("ffprobe: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("ffprobe's answer: {e}"))?;
    let container = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    Ok(parse(&v, container, size_bytes))
}

/// ffprobe's JSON (`-show_format -show_streams -show_chapters`) in the panel's terms.
pub fn parse(v: &Value, container: String, size_bytes: u64) -> MediaInfo {
    // ffprobe writes some numbers as strings (`"600.5"`) and others as numbers (`1080`).
    let num = |x: Option<&Value>| x.and_then(|x| x.as_f64().or_else(|| x.as_str()?.parse::<f64>().ok()));
    let int = |x: Option<&Value>| num(x).filter(|n| *n > 0.0).map(|n| n as u64);
    let text = |x: Option<&Value>| x.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    let format = v.get("format");
    let mut info = MediaInfo {
        container,
        size_bytes,
        duration_s: num(format.and_then(|f| f.get("duration"))).unwrap_or(0.0),
        bit_rate: int(format.and_then(|f| f.get("bit_rate"))),
        chapters: v.get("chapters").and_then(Value::as_array).map_or(0, Vec::len),
        ..MediaInfo::default()
    };
    for s in v.get("streams").and_then(Value::as_array).into_iter().flatten() {
        let codec = text(s.get("codec_name")).unwrap_or_else(|| "unknown".into());
        let tag = |k: &str| text(s.get("tags").and_then(|t| t.get(k)));
        let flag = |k: &str| s.get("disposition").and_then(|d| d.get(k)).and_then(Value::as_i64) == Some(1);
        let language = tag("language").filter(|l| l != "und");
        match s.get("codec_type").and_then(Value::as_str) {
            Some("video") if flag("attached_pic") => info.cover = true,
            Some("video") => info.video.push(VideoStream {
                codec,
                profile: text(s.get("profile")),
                width: int(s.get("width")).unwrap_or(0) as u32,
                height: int(s.get("height")).unwrap_or(0) as u32,
                fps: s.get("avg_frame_rate").and_then(Value::as_str).and_then(rate),
                bit_rate: int(s.get("bit_rate")).or_else(|| tag("BPS").and_then(|b| b.parse().ok())),
                hdr: match s.get("color_transfer").and_then(Value::as_str) {
                    Some("smpte2084") => Some("HDR10"),
                    Some("arib-std-b67") => Some("HLG"),
                    _ => None,
                }
                .map(str::to_owned),
            }),
            Some("audio") => info.audio.push(AudioStream {
                codec,
                channels: int(s.get("channels")).unwrap_or(0) as u32,
                sample_rate: int(s.get("sample_rate")).map(|r| r as u32),
                bit_rate: int(s.get("bit_rate")).or_else(|| tag("BPS").and_then(|b| b.parse().ok())),
                language,
                default: flag("default"),
            }),
            Some("subtitle") => info.subtitles.push(SubtitleStream { codec, language }),
            Some("attachment") => match tag("mimetype").as_deref() {
                Some(m) if m.starts_with("image/") => info.cover = true,
                _ => info.attachments.push(tag("filename").unwrap_or_else(|| "attachment".into())),
            },
            _ => {}
        }
    }
    info
}

/// `"30000/1001"` → 29.97; `"0/0"` → none.
fn rate(r: &str) -> Option<f64> {
    let (n, d) = r.split_once('/')?;
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    (n > 0.0 && d > 0.0).then(|| (n / d * 100.0).round() / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mkv_bundle() {
        // ffprobe's answer for a tubekeep MKV: AV1 + Opus, a subtitle, the cover and info.json attached.
        let v = json!({
            "streams": [
                {"codec_type": "video", "codec_name": "av1", "profile": "Main", "width": 1920, "height": 1080,
                 "avg_frame_rate": "30000/1001", "color_transfer": "bt709", "disposition": {"attached_pic": 0},
                 "tags": {"BPS": "1500000"}},
                {"codec_type": "audio", "codec_name": "opus", "channels": 2, "sample_rate": "48000",
                 "disposition": {"default": 1}, "tags": {"language": "eng"}},
                {"codec_type": "audio", "codec_name": "opus", "channels": 2, "disposition": {"default": 0},
                 "tags": {"language": "spa"}},
                {"codec_type": "subtitle", "codec_name": "subrip", "tags": {"language": "und"}},
                {"codec_type": "attachment", "codec_name": "mjpeg", "tags": {"filename": "cover.jpg", "mimetype": "image/jpeg"}},
                {"codec_type": "attachment", "tags": {"filename": "info.json", "mimetype": "application/json"}}
            ],
            "chapters": [{}, {}, {}],
            "format": {"duration": "600.5", "bit_rate": "1700000"}
        });
        let i = parse(&v, "mkv".into(), 123);
        assert_eq!((i.duration_s, i.bit_rate, i.chapters, i.cover), (600.5, Some(1_700_000), 3, true));
        let s = &i.video[0];
        assert_eq!((s.codec.as_str(), s.height, s.fps, s.bit_rate, s.hdr.as_deref()), ("av1", 1080, Some(29.97), Some(1_500_000), None));
        assert_eq!(i.audio.len(), 2);
        assert!(i.audio[0].default && !i.audio[1].default);
        assert_eq!(i.audio[1].language.as_deref(), Some("spa"));
        assert_eq!(i.subtitles[0].language, None, "und is no language");
        assert_eq!(i.attachments, ["info.json"], "the cover is not listed as an attachment");
    }

    #[test]
    fn mp4_cover_and_hdr() {
        let v = json!({"streams": [
            {"codec_type": "video", "codec_name": "vp9", "width": 3840, "height": 2160, "avg_frame_rate": "60/1",
             "color_transfer": "smpte2084", "bit_rate": "20000000"},
            {"codec_type": "video", "codec_name": "mjpeg", "disposition": {"attached_pic": 1}},
            {"codec_type": "audio", "codec_name": "aac", "channels": 6, "avg_frame_rate": "0/0"}
        ], "format": {}});
        let i = parse(&v, "mp4".into(), 1);
        assert_eq!(i.video.len(), 1, "the cover is not a video stream");
        assert!(i.cover);
        assert_eq!((i.video[0].hdr.as_deref(), i.video[0].fps), (Some("HDR10"), Some(60.0)));
        assert_eq!(i.audio[0].channels, 6);
        assert_eq!(rate("0/0"), None);
    }
}

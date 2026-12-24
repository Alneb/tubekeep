//! Looking into a file: what it holds, the date in its tags, a picture for it. Read with ffprobe and ffmpeg; the file
//! itself is never changed.

use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use tubekeep_core::VideoId;
use tubekeep_files::mediainfo::{self, MediaInfo};

pub struct Look {
    pub info: MediaInfo,
    /// The container's tags, names in lower case.
    tags: Vec<(String, String)>,
}

impl Look {
    fn tag(&self, name: &str) -> Option<&str> {
        self.tags.iter().find(|(k, _)| k == name).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
    }

    /// The day the file says it was made (`YYYY-MM-DD`). A camera that lost its clock writes 1970 or 1904: ignored.
    pub fn date(&self) -> Option<String> {
        ["date", "creation_time", "com.apple.quicktime.creationdate"].iter().filter_map(|t| self.tag(t)).find_map(|v| {
            let digits: String = v.chars().take(10).filter(char::is_ascii_digit).collect();
            let d = jiff::civil::Date::strptime("%Y%m%d", digits.get(..8)?).ok()?;
            (d.year() > 1970).then(|| d.to_string())
        })
    }

    pub fn description(&self) -> Option<&str> {
        ["description", "synopsis", "comment"].iter().find_map(|t| self.tag(t))
    }
}

/// The only kinds of file ffprobe may take it for. A text file named `.mp4` can be a playlist naming other files of
/// the server, or addresses to open: those kinds are not in the list, so they are refused before anything follows them.
const FORMATS: &str = "matroska,webm,mov,mp4,m4a,3gp,avi,flv,asf,mpegts,mpeg,mpegvideo,ogg,mp3,aac,flac,wav";

/// Reads the headers. An unreadable or unfinished file is an error in words for the user.
pub fn look(path: &Path, name: &str) -> Result<Look, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    let out = Command::new("ffprobe")
        // `file:`: a name must never be read as another kind of address.
        .args(["-v", "error", "-format_whitelist", FORMATS, "-show_format", "-show_streams", "-show_chapters", "-of", "json"])
        .arg(address(path))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe could not run: {e}"))?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let info = mediainfo::parse(&v, crate::plan::ext(name), size);
    if !out.status.success() || (info.video.is_empty() && info.audio.is_empty()) {
        return Err("it cannot be read as a video: damaged, or not completely copied".into());
    }
    let tags = v
        .pointer("/format/tags")
        .and_then(Value::as_object)
        .map(|o| o.iter().filter_map(|(k, v)| Some((k.to_lowercase(), v.as_str()?.to_owned()))).collect())
        .unwrap_or_default();
    Ok(Look { info, tags })
}

fn address(path: &Path) -> std::ffi::OsString {
    let mut a = std::ffi::OsString::from("file:");
    a.push(path);
    a
}

/// A JPEG for the video: the cover inside the file, else a telling frame a tenth of the way in.
pub fn picture(path: &Path, look: &Look) -> Option<Vec<u8>> {
    let cover = || {
        ffmpeg_picture(|c| {
            c.arg("-i").arg(address(path)).args(["-map", "0:v", "-map", "-0:V", "-frames:v", "1"]);
        })
    };
    let frame = |at: f64| {
        ffmpeg_picture(|c| {
            c.args(["-ss", &format!("{at:.2}"), "-i"]).arg(address(path));
            // The most typical of the next frames: neither black nor half a cross-fade.
            c.args(["-map", "0:V:0", "-frames:v", "1", "-vf", "thumbnail=60,scale='min(1280,iw)':-2"]);
        })
    };
    let has_cover = look.info.cover.then(cover).flatten();
    has_cover.or_else(|| {
        if look.info.video.is_empty() {
            return None;
        }
        frame(look.info.duration_s * 0.1).or_else(|| frame(0.0))
    })
}

/// The frame at `second`, for a thumbnail the user picks.
pub fn frame_at(path: &Path, second: f64) -> Option<Vec<u8>> {
    ffmpeg_picture(|c| {
        c.args(["-ss", &format!("{second:.2}"), "-i"]).arg(address(path));
        c.args(["-map", "0:V:0", "-frames:v", "1", "-vf", "scale='min(1280,iw)':-2"]);
    })
}

fn ffmpeg_picture(args: impl FnOnce(&mut Command)) -> Option<Vec<u8>> {
    let mut c = Command::new("ffmpeg");
    c.args(["-nostdin", "-v", "error"]);
    args(&mut c);
    let out = c.args(["-q:v", "3", "-c:v", "mjpeg", "-f", "image2pipe", "-"]).stdin(Stdio::null()).output().ok()?;
    out.stdout.starts_with(&[0xFF, 0xD8, 0xFF]).then_some(out.stdout)
}

/// What a picture really is, by its first bytes: `jpg`, `png` or `webp`. A name can say anything.
pub fn picture_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

/// One sample of the fingerprint.
const SAMPLE: u64 = 1 << 20;

/// The own id of a file: from its size and three samples (start, middle, end), so a file of many gigabytes takes no
/// longer than a small one. Two files that differ only elsewhere would need the same length to the byte.
pub fn own_id(path: &Path) -> std::io::Result<VideoId> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let mut hash = Sha256::new();
    hash.update(size.to_le_bytes());
    let mut buf = Vec::with_capacity(SAMPLE as usize);
    for at in [0, (size / 2).saturating_sub(SAMPLE / 2), size.saturating_sub(SAMPLE)] {
        f.seek(SeekFrom::Start(at))?;
        buf.clear();
        (&mut f).take(SAMPLE).read_to_end(&mut buf)?;
        hash.update(&buf);
    }
    let mut first = [0; 8];
    first.copy_from_slice(&hash.finalize()[..8]);
    Ok(VideoId::own(u64::from_be_bytes(first)))
}

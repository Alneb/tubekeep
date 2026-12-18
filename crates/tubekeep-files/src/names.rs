//! File and folder names (docs/LAYOUT.md): readable, frozen at download, and always ending in the
//! bracketed id so the index can be rebuilt without trusting the title.

use tubekeep_core::{ChannelId, VideoId};
use unicode_normalization::UnicodeNormalization;

/// Longest name in bytes (ext4/btrfs allow 255; the stem leaves room for the longest sidecar suffix,
/// e.g. `.live_chat.json.zst` or `.pt-BR.auto.json3.zst`).
pub const MAX_STEM_BYTES: usize = 180;

/// The players' thumbnail next to the media: `<stem>-thumb.jpg` (Jellyfin and Kodi look for this name).
pub const THUMB_SUFFIX: &str = "-thumb.jpg";

/// `<Channel Name> [<channel id>]`.
pub fn channel_dir(name: &str, id: &ChannelId) -> String {
    let suffix = format!(" [{id}]");
    let clean = sanitize(name);
    let name = if clean.is_empty() { "Unknown channel".to_owned() } else { clean };
    format!("{}{suffix}", truncate(&name, MAX_STEM_BYTES - suffix.len()))
}

/// `<YYYY-MM-DD> <Title> [<video id>]` — the date part is omitted when YouTube gave none.
pub fn video_stem(upload_date: Option<&str>, title: &str, id: &VideoId) -> String {
    let suffix = format!(" [{id}]");
    let prefix = upload_date.map(|d| format!("{d} ")).unwrap_or_default();
    let clean = sanitize(title);
    let title = if clean.is_empty() { "Untitled".to_owned() } else { clean };
    let room = MAX_STEM_BYTES - suffix.len() - prefix.len();
    format!("{prefix}{}{suffix}", truncate(&title, room))
}

/// The video id at the end of a stem: `… [dQw4w9WgXcQ]`.
pub fn video_id_of_stem(stem: &str) -> Option<VideoId> {
    bracketed_suffix(stem)?.parse().ok()
}

/// The channel id at the end of a folder name: `… [UC…]`.
pub fn channel_id_of_dir(dir: &str) -> Option<ChannelId> {
    bracketed_suffix(dir)?.parse().ok()
}

fn bracketed_suffix(s: &str) -> Option<&str> {
    let inner = s.strip_suffix(']')?;
    let open = inner.rfind(" [")?;
    Some(&inner[open + 2..])
}

/// Makes a title safe as one path component on Linux, macOS and Windows shares (SMB):
/// NFC; control characters dropped; `/ \ : * ? " < > |` replaced by look-alikes (so the title still
/// reads the same); runs of whitespace collapsed; no leading/trailing dots or spaces.
pub fn sanitize(s: &str) -> String {
    let mapped: String = s
        .nfc()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '/' => '∕',
            '\\' => '⧵',
            ':' => '꞉',
            '*' => '∗',
            '?' => '？',
            '"' => '＂',
            '<' => '‹',
            '>' => '›',
            '|' => '∣',
            c if c.is_whitespace() => ' ',
            c => c,
        })
        .collect();
    let collapsed = mapped.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    collapsed.trim_matches(|c| c == '.' || c == ' ').to_owned()
}

/// Cuts to at most `max` bytes on a character boundary and marks the cut with `…`, never leaving a
/// trailing space or dot before it.
fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max.saturating_sub('…'.len_utf8());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", s[..end].trim_end_matches(['.', ' ']))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vid() -> VideoId {
        "dQw4w9WgXcQ".parse().expect("id")
    }

    #[test]
    fn stems_and_round_trip() {
        let s = video_stem(Some("2009-10-25"), "Rick Astley - Never Gonna Give You Up (Official Video)", &vid());
        assert_eq!(s, "2009-10-25 Rick Astley - Never Gonna Give You Up (Official Video) [dQw4w9WgXcQ]");
        assert_eq!(video_id_of_stem(&s), Some(vid()));
        let c: ChannelId = "UCuAXFkgsw1L7xaCfnd5JJOw".parse().expect("id");
        let d = channel_dir("Rick Astley", &c);
        assert_eq!(d, "Rick Astley [UCuAXFkgsw1L7xaCfnd5JJOw]");
        assert_eq!(channel_id_of_dir(&d), Some(c));
    }

    #[test]
    fn hostile_titles() {
        assert_eq!(sanitize("a/b\\c:d*e?f\"g<h>i|j"), "a∕b⧵c꞉d∗e？f＂g‹h›i∣j");
        assert_eq!(sanitize("  ..hidden. \n\t title..  "), "hidden. title");
        assert_eq!(sanitize("e\u{301}"), "é", "NFC");
        assert_eq!(video_stem(None, "...", &vid()), "Untitled [dQw4w9WgXcQ]");
        assert_eq!(video_id_of_stem("no id here"), None);
        assert_eq!(video_id_of_stem("x [tooshort]"), None);
    }

    #[test]
    fn long_titles_keep_date_and_id() {
        let title = "Ünïcödé ".repeat(60);
        let s = video_stem(Some("2024-05-03"), &title, &vid());
        assert!(s.len() <= MAX_STEM_BYTES, "{} bytes", s.len());
        assert!(s.starts_with("2024-05-03 Ünïcödé"));
        assert!(s.ends_with("… [dQw4w9WgXcQ]"), "{s}");
        assert_eq!(video_id_of_stem(&s), Some(vid()));
    }
}

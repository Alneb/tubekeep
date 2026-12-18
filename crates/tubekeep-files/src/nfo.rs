//! Jellyfin/Kodi `.nfo` sidecars: a channel is a "show", a video is an "episode".
//!
//! Season = upload year; episode = `MMDD`·100 + upload hour, so episodes sort by time inside a season
//! without tubekeep having to number them (two uploads in the same hour share a number, which players
//! accept). Written by hand rather than through an XML library: the shape is tiny and fixed, and every
//! text value goes through [`esc`].

use tubekeep_ytdlp::VideoInfo;

/// XML text escaping, plus removal of characters XML 1.0 forbids (control characters other than tab/LF/CR).
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            '\t' | '\n' | '\r' => o.push(c),
            c if c.is_control() => {}
            c => o.push(c),
        }
    }
    o
}

/// The episode `.nfo` for one video. `upload_hour` comes from yt-dlp's `timestamp` (UTC) when present.
pub fn episode(info: &VideoInfo, upload_hour: Option<u8>) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<episodedetails>\n");
    let mut tag = |name: &str, value: &str| x.push_str(&format!("  <{name}>{}</{name}>\n", esc(value)));
    tag("title", &info.title);
    tag("showtitle", &info.channel_name);
    tag("plot", &info.description);
    tag("studio", &info.channel_name);
    if let Some(date) = &info.upload_date {
        tag("aired", date);
        tag("premiered", date);
        if let (Some(y), Some(md)) = (date.get(..4), date.get(5..10)) {
            tag("season", y);
            let mmdd: u32 = md.replace('-', "").parse().unwrap_or(0);
            tag("episode", &(mmdd * 100 + u32::from(upload_hour.unwrap_or(0))).to_string());
        }
    }
    if let Some(d) = info.duration_seconds {
        tag("runtime", &d.div_ceil(60).to_string());
    }
    for t in &info.tags {
        tag("tag", t);
    }
    x.push_str(&format!("  <uniqueid type=\"youtube\" default=\"true\">{}</uniqueid>\n</episodedetails>\n", info.id));
    x
}

/// The show `.nfo` for a channel folder. `description` comes from a channel probe when one was made.
pub fn show(name: &str, channel_id: &str, description: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<tvshow>\n  <title>{}</title>\n  <plot>{}</plot>\n  <studio>{}</studio>\n  <uniqueid type=\"youtube\" default=\"true\">{}</uniqueid>\n</tvshow>\n",
        esc(name),
        esc(description),
        esc(name),
        esc(channel_id)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_strips() {
        assert_eq!(esc("a<b>&\"c'\u{0}\u{1b}d\n"), "a&lt;b&gt;&amp;&quot;c&apos;d\n");
    }

    #[test]
    fn episode_numbers() {
        let info = VideoInfo::from_json(&serde_json::json!({
            "id": "jNQXAC9IVRw", "title": "Me <at> the zoo", "channel": "jawed",
            "channel_id": "UC4QobU6STFB0P71PMvOGN5A", "upload_date": "20050424", "duration": 19, "tags": ["zoo"]
        }))
        .expect("info");
        let x = episode(&info, Some(3));
        assert!(x.contains("<title>Me &lt;at&gt; the zoo</title>"));
        assert!(x.contains("<season>2005</season>"));
        assert!(x.contains("<episode>42403</episode>"));
        assert!(x.contains("<runtime>1</runtime>"));
        assert!(x.contains("<uniqueid type=\"youtube\" default=\"true\">jNQXAC9IVRw</uniqueid>"));
    }
}

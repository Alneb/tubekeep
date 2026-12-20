//! Jellyfin/Kodi `.nfo` sidecars: a channel is a "show", a video is an "episode".
//!
//! Season = upload year, and no episode number: Jellyfin orders a season's episodes by their air date, as with
//! TubeArchivist's plugin (whose default also leaves the number out). An earlier scheme (`MMDD`·100 + upload
//! hour) gave numbers like 10417; [`without_episode_number`] takes it out of `.nfo` files already written.
//! Written by hand rather than through an XML library: the shape is tiny and fixed, and every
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

/// The episode `.nfo` for one video.
pub fn episode(info: &VideoInfo) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<episodedetails>\n");
    let mut tag = |name: &str, value: &str| x.push_str(&format!("  <{name}>{}</{name}>\n", esc(value)));
    tag("title", &info.title);
    tag("showtitle", &info.channel_name);
    tag("plot", &info.description);
    tag("studio", &info.channel_name);
    if let Some(date) = &info.upload_date {
        tag("aired", date);
        tag("premiered", date);
        if let Some(y) = date.get(..4) {
            tag("season", y);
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

/// An episode `.nfo` (tubekeep's or one Jellyfin saved) with its `<episode>` lines taken out; `None` when it has
/// none, or is not an episode's.
pub fn without_episode_number(text: &str) -> Option<String> {
    if !text.contains("<episodedetails") {
        return None;
    }
    let mut changed = false;
    let kept: Vec<&str> = text
        .split_inclusive('\n')
        .filter(|l| {
            let t = l.trim_start();
            let drop = t.starts_with("<episode>") || t.starts_with("<episode/>");
            changed |= drop;
            !drop
        })
        .collect();
    changed.then(|| kept.concat())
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
        let x = episode(&info);
        assert!(x.contains("<title>Me &lt;at&gt; the zoo</title>"));
        assert!(x.contains("<season>2005</season>"));
        assert!(!x.contains("<episode>"));
        assert_eq!(without_episode_number(&x), None);
        assert!(x.contains("<runtime>1</runtime>"));
        assert!(x.contains("<uniqueid type=\"youtube\" default=\"true\">jNQXAC9IVRw</uniqueid>"));
    }

    #[test]
    fn old_episode_numbers_come_out() {
        let old = "<episodedetails>\n  <season>2026</season>\n  <episode>10417</episode>\n  <title>t</title>\n</episodedetails>\n";
        assert_eq!(
            without_episode_number(old).as_deref(),
            Some("<episodedetails>\n  <season>2026</season>\n  <title>t</title>\n</episodedetails>\n")
        );
        assert_eq!(without_episode_number("<tvshow>\n  <episode>1</episode>\n</tvshow>\n"), None);
    }
}

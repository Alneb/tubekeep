//! What a file's name says: a title, a date, a YouTube id. Pure text, nothing is read from disk. Everything here is a
//! suggestion the user can change, so when in doubt the name is left as it is.

use jiff::civil::Date;
use tubekeep_core::YtVideoId;

/// What a name (without its ending) says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub title: String,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    pub youtube: Option<YtVideoId>,
}

/// Reads a file name without its ending.
pub fn name(stem: &str) -> Named {
    let youtube = youtube_id(stem);
    let spaced = respace(stem);
    // The date last: `Title 2024-05-03 [id] 1080p` has it at the end only without the rest.
    let (kept, date) = take_date(&drop_junk(&drop_brackets(&spaced)));
    let title = tidy(&kept);
    // Nothing but a date, an id or junk: the plain name says more than an empty title.
    let title = if title.chars().any(char::is_alphanumeric) { title } else { tidy(&spaced) };
    Named { title: if title.is_empty() { "Untitled".into() } else { title }, date, youtube }
}

/// `My.Holiday_2019` → `My Holiday 2019`: a name without spaces uses something else for them.
fn respace(stem: &str) -> String {
    if stem.contains(char::is_whitespace) {
        return stem.to_owned();
    }
    let body = stem.trim_end_matches('.'); // `Wait...` keeps its dots
    let dots = body.matches('.').count() >= 2;
    body.chars().map(|c| if c == '_' || (c == '.' && dots) { ' ' } else { c }).collect::<String>() + &stem[body.len()..]
}

/// The groups in square brackets, as `(start, end, content)` in bytes, outside the brackets.
fn groups(s: &str, open: char, close: char) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(a) = s[from..].find(open).map(|i| i + from) {
        let Some(b) = s[a..].find(close).map(|i| i + a) else { break };
        out.push((a, b + close.len_utf8(), &s[a + open.len_utf8()..b]));
        from = b + close.len_utf8();
    }
    out
}

/// Removes `[40318275]`, `[a1B2c3]`, `[1080p]`, `(x264)`: ids and technical words. `[Remastered]` and `(2019)` stay.
fn drop_brackets(s: &str) -> String {
    let id = |c: &str| {
        !c.contains(' ') && c.chars().any(|x| x.is_ascii_digit()) && c.chars().all(|x| x.is_ascii_alphanumeric() || "-_".contains(x))
    };
    let junk = |c: &str| c.split([' ', ',']).filter(|w| !w.is_empty()).all(|w| technical(w) || soft(w));
    let mut out = s.to_owned();
    for (a, b, c) in groups(s, '[', ']').into_iter().rev() {
        // A date is no id: `take_date` reads it.
        if (id(c) && find_date(c).is_none()) || youtube_shape(c).is_some() || junk(c) {
            out.replace_range(a..b, " ");
        }
    }
    let inner = out.clone();
    for (a, b, c) in groups(&inner, '(', ')').into_iter().rev() {
        if junk(c) {
            out.replace_range(a..b, " ");
        }
    }
    out
}

/// Words that only ever describe the file: a resolution, a codec.
fn technical(w: &str) -> bool {
    let w = w.to_ascii_lowercase();
    let resolution = w.strip_suffix(['p', 'i']).is_some_and(|n| (3..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()));
    let size = w
        .split_once('x')
        .is_some_and(|(a, b)| a.len() >= 3 && b.len() >= 3 && [a, b].iter().all(|n| n.bytes().all(|c| c.is_ascii_digit())));
    // `x264-GROUP` too.
    let codec = [
        "x264", "x265", "h264", "h265", "h.264", "h.265", "hevc", "web-dl", "webrip", "bluray", "brrip", "bdrip", "dvdrip", "hdtv", "hdrip",
    ]
    .iter()
    .any(|k| w.strip_prefix(k).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')));
    resolution || size || codec || matches!(w.as_str(), "av1" | "vp9" | "aac" | "10bit" | "60fps" | "30fps")
}

/// Words that describe the file only beside the ones above: on their own they may belong to a title.
fn soft(w: &str) -> bool {
    matches!(
        w.to_ascii_lowercase().as_str(),
        "4k" | "8k" | "hd" | "fhd" | "uhd" | "hdr" | "sdr" | "web" | "avc" | "opus" | "mp4" | "mkv" | "webm"
    )
}

/// Takes out the technical words, and the soft ones that stand next to them.
fn drop_junk(s: &str) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut out = vec![true; words.len()];
    for i in 0..words.len() {
        if technical(words[i]) {
            out[i] = false;
            for j in (0..i).rev().take_while(|j| soft(words[*j])) {
                out[j] = false;
            }
            for j in (i + 1..words.len()).take_while(|j| soft(words[*j])) {
                out[j] = false;
            }
        }
    }
    let kept: Vec<&str> = words.iter().zip(&out).filter(|(_, k)| **k).map(|(w, _)| *w).collect();
    if kept.is_empty() { s.to_owned() } else { kept.join(" ") }
}

/// The date in the text, with where it stands: `2024-05-03`, `2024.05.03`, `20240503`, `03.05.2024` (day first).
fn find_date(s: &str) -> Option<(usize, usize, String)> {
    let b = s.as_bytes();
    let digits = |at: usize, n: usize| -> Option<i16> {
        let part = b.get(at..at + n)?;
        part.iter().all(u8::is_ascii_digit).then(|| part.iter().fold(0, |v, d| v * 10 + i16::from(d - b'0')))
    };
    let sep = |at: usize| b.get(at).copied().filter(|c| b"-._ /".contains(c));
    let free = |a: usize, z: usize| {
        (a == 0 || !b[a - 1].is_ascii_alphanumeric())
            && b.get(z).is_none_or(|c| !c.is_ascii_digit() && !c.is_ascii_alphabetic() || *c == b'T')
    };
    let valid = |y: i16, m: i16, d: i16| {
        let date = Date::new(y, i8::try_from(m).ok()?, i8::try_from(d).ok()?).ok()?;
        let tomorrow = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC).date().tomorrow().ok()?;
        (y >= 1900 && date <= tomorrow).then(|| date.to_string())
    };
    for (a, c) in b.iter().enumerate() {
        if !c.is_ascii_digit() {
            continue;
        }
        let forms = [
            // (year at, month at, day at, length, separators at)
            (0, 5, 8, 10, Some((4, 7))),
            (6, 3, 0, 10, Some((2, 5))),
            (0, 4, 6, 8, None),
        ];
        for (y, m, d, len, seps) in forms {
            if !free(a, a + len) || seps.is_some_and(|(p, q)| sep(a + p).is_none() || sep(a + p) != sep(a + q)) {
                continue;
            }
            if let (Some(y), Some(m), Some(d)) = (digits(a + y, 4), digits(a + m, 2), digits(a + d, 2))
                && let Some(date) = valid(y, m, d)
            {
                return Some((a, a + len, date));
            }
        }
    }
    None
}

/// Reads the date and takes it out of the text where it is only a stamp: at the start, at the end, or in brackets. In
/// the middle of a sentence it stays. A time of day right after it goes with it (`2024-05-03 14-22-10`).
fn take_date(s: &str) -> (String, Option<String>) {
    let Some((a, z, date)) = find_date(s) else { return (s.to_owned(), None) };
    let z = z + time_after(&s[z..]);
    let edge = |t: &str| !t.chars().any(char::is_alphanumeric);
    let bracketed = s[..a].ends_with(['[', '(']) && s[z..].starts_with([']', ')']);
    let (a, z) = if bracketed { (a - 1, z + 1) } else { (a, z) };
    let text = if bracketed || edge(&s[..a]) || edge(&s[z..]) { format!("{} {}", &s[..a], &s[z..]) } else { s.to_owned() };
    (text, Some(date))
}

/// The length of a time of day at the start of `s`: ` 14-22-10`, `T14:22`, `_142210`.
fn time_after(s: &str) -> usize {
    let b = s.as_bytes();
    if !b.first().is_some_and(|c| b" _T-".contains(c)) {
        return 0;
    }
    let mut end = 0;
    let mut numbers = 0;
    let mut i = 1;
    while numbers < 3 && b.get(i..i + 2).is_some_and(|n| n.iter().all(u8::is_ascii_digit)) {
        i += 2;
        numbers += 1;
        end = i;
        if b.get(i).is_some_and(|c| b"-:._h".contains(c)) {
            i += 1;
        }
    }
    if numbers >= 2 && !b.get(end).is_some_and(u8::is_ascii_alphanumeric) { end } else { 0 }
}

/// Collapses spaces, evens out dashes glued to one side (`FINAL- T2`) and doubled dots (`Cap.. 4`), and drops
/// separators left at the ends.
fn tidy(s: &str) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        let mut w = (*w).to_owned();
        if w.ends_with("..") && !w.ends_with("...") {
            w.pop();
        }
        if w.len() > 1 && i + 1 < words.len() && w.ends_with('-') && !w.ends_with("--") {
            w.insert(w.len() - 1, ' ');
        }
        // `-T2` after a space is a separator; `-5` may be a number.
        if i > 0 && w.strip_prefix('-').is_some_and(|r| r.starts_with(char::is_alphabetic)) {
            w.insert(1, ' ');
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&w);
    }
    while out.contains(" - - ") {
        out = out.replace(" - - ", " - ");
    }
    out.trim_start_matches([' ', '-', '_', '.', ',', '·', '|']).trim_end_matches([' ', '-', '_', ',', '·', '|']).to_owned()
}

/// The YouTube id in brackets in a name, as yt-dlp and tubekeep write it: `Title [dQw4w9WgXcQ]`. The last one that
/// looks like one.
pub fn youtube_id(stem: &str) -> Option<YtVideoId> {
    groups(stem, '[', ']').into_iter().rev().find_map(|(_, _, c)| youtube_shape(c))
}

/// 11 characters of the id alphabet that are no word and no number. An id holds 64 bits in 66, so only 16 characters
/// can end it; and in practice it mixes cases or digits, unlike `[Subtitulado]` or `[40318275001]`.
fn youtube_shape(s: &str) -> Option<YtVideoId> {
    let id: YtVideoId = s.parse().ok()?;
    let ends = s.ends_with(|c| "AEIMQUYcgkosw048".contains(c));
    let has = |f: fn(&char) -> bool| s.chars().skip(1).any(|c| f(&c));
    let kinds = [has(char::is_ascii_lowercase), has(char::is_ascii_uppercase), has(char::is_ascii_digit)];
    (ends && kinds.iter().filter(|k| **k).count() >= 2 && !file_stamp(s)).then_some(id)
}

/// `1080p-60fps`, `2024-05-03a`: made of words that describe the file.
fn file_stamp(s: &str) -> bool {
    s.split(['-', '_']).all(|w| technical(w) || soft(w)) || find_date(s).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(s: &str) -> String {
        name(s).title
    }

    #[test]
    fn titles_lose_ids_and_technical_words_only() {
        for (from, to) in [
            ("El lago está frío [40318275]", "El lago está frío"),
            ("Rosa - Cap. 3 - El Faro -T2 - Juegos de Mesa 1ª", "Rosa - Cap. 3 - El Faro - T2 - Juegos de Mesa 1ª"),
            ("Rosa - Cap.. 4 - El Mar - FINAL- T2", "Rosa - Cap. 4 - El Mar - FINAL - T2"),
            ("Concert [Remastered] (2019)", "Concert [Remastered] (2019)"),
            ("Talk (1080p, x264)", "Talk"),
            ("My.Holiday.In.Rome.1080p.WEB-DL.x264-GRP", "My Holiday In Rome"),
            ("my_first_video", "my first video"),
            ("Why 4K is enough", "Why 4K is enough"),
            ("Demo 4K 60fps", "Demo"),
            ("Crossing the pass 2024-05-03 [40296113] 1080p", "Crossing the pass"),
            ("湖の朝 [a1b2c3]", "湖の朝"),
            ("Wait...", "Wait..."),
            ("v1.2", "v1.2"),
            ("1080p", "1080p"),
            ("[40318275]", "[40318275]"),
            ("It was -5 degrees", "It was -5 degrees"),
        ] {
            assert_eq!(title(from), to, "{from}");
        }
    }

    #[test]
    fn dates_are_read_and_taken_out_at_the_edges() {
        for (from, to, date) in [
            ("2024-05-03 The lake", "The lake", Some("2024-05-03")),
            ("The lake 20240503", "The lake", Some("2024-05-03")),
            ("The lake (03.05.2024)", "The lake", Some("2024-05-03")),
            ("2024-05-03 14-22-10", "2024-05-03 14-22-10", Some("2024-05-03")),
            ("Recording 2024-05-03 14-22-10", "Recording", Some("2024-05-03")),
            ("The day 2024-05-03 at the lake", "The day 2024-05-03 at the lake", Some("2024-05-03")),
            ("Room 20249999", "Room 20249999", None),
            ("Not 2999-01-01 yet", "Not 2999-01-01 yet", None),
            ("Lap 120240503", "Lap 120240503", None),
        ] {
            let n = name(from);
            assert_eq!((n.title.as_str(), n.date.as_deref()), (to, date), "{from}");
        }
    }

    #[test]
    fn only_a_real_looking_youtube_id_counts() {
        let id = |s: &str| youtube_id(s).map(|i| i.to_string());
        assert_eq!(id("Song [dQw4w9WgXcQ]").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(id("2005-04-24 Me at the zoo [jNQXAC9IVRw]").as_deref(), Some("jNQXAC9IVRw"));
        for no in [
            "Film [Subtitulado]",
            "Film [40318275000]",
            "Film [SUBTITULADO]",
            "Film dQw4w9WgXcQ",
            "Film [1080p-60fps]",
            "x [2024-05-034]",
            "a [b",
        ] {
            assert_eq!(id(no), None, "{no}");
        }
        assert_eq!(title("Song [dQw4w9WgXcQ]"), "Song");
    }
}

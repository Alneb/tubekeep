//! Subtitle tracks: read YouTube's originals into plain cues, write SRT and WebVTT for players.
//!
//! The original file is always kept as served (zstd-compressed); this conversion only adds the formats
//! players read. YouTube's automatic captions arrive "rolling" (each cue repeats the previous line and adds
//! words with inline timestamps); both readers flatten that into one line per cue without repeats.

use serde_json::Value;

/// One caption: start/end in milliseconds and its text (may contain newlines).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// The formats tubekeep can read. Anything else (srv3, ttml, live_chat's json) is kept as the original only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    Json3,
    /// WebVTT, and SRT, which differs only in the comma of its times.
    Vtt,
    /// SubStation Alpha: the words and the times, without the styling.
    Ass,
}

impl SourceFormat {
    pub fn from_ext(ext: &str) -> Option<SourceFormat> {
        match ext {
            "json3" => Some(SourceFormat::Json3),
            "vtt" | "srt" => Some(SourceFormat::Vtt),
            "ass" => Some(SourceFormat::Ass),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SubError {
    #[error("subtitle is not valid json3: {0}")]
    Json(#[from] serde_json::Error),
}

pub fn parse(format: SourceFormat, text: &str) -> Result<Vec<Cue>, SubError> {
    let cues = match format {
        SourceFormat::Json3 => parse_json3(text)?,
        SourceFormat::Vtt => parse_vtt(text),
        SourceFormat::Ass => parse_ass(text),
    };
    Ok(tidy(cues))
}

/// json3: `{"events": [{"tStartMs", "dDurationMs", "segs": [{"utf8"}]}]}`. Events without text (window
/// definitions, `"\n"` line breaks of rolling captions) are skipped.
fn parse_json3(text: &str) -> Result<Vec<Cue>, SubError> {
    let v: Value = serde_json::from_str(text)?;
    let events = v.get("events").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(events
        .iter()
        .filter_map(|e| {
            let start = e.get("tStartMs")?.as_u64()?;
            let dur = e.get("dDurationMs").and_then(Value::as_u64).unwrap_or(0);
            let text: String = e.get("segs")?.as_array()?.iter().filter_map(|s| s.get("utf8").and_then(Value::as_str)).collect();
            let text = text.trim().to_owned();
            (!text.is_empty()).then_some(Cue { start_ms: start, end_ms: start + dur, text })
        })
        .collect())
}

/// WebVTT, including YouTube's rolling auto-captions (`<00:00:01.230><c> word</c>` inline tags).
fn parse_vtt(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((a, b)) = line.split_once("-->") else { continue };
        let (Some(start), Some(end)) = (vtt_time(a.trim()), vtt_time(b.trim().split(' ').next().unwrap_or(""))) else {
            continue;
        };
        let mut body = Vec::new();
        while let Some(l) = lines.peek() {
            // A blank line ends the cue; so does the next cue's timing line when the two ran together.
            if l.trim().is_empty() || timing(l).is_some() {
                break;
            }
            body.push(strip_tags(l));
            lines.next();
        }
        // The next cue's number, when the cues ran together.
        if lines.peek().is_some_and(|l| timing(l).is_some()) && body.last().is_some_and(|l| l.trim().chars().all(|c| c.is_ascii_digit())) {
            body.pop();
        }
        let body: Vec<String> = body.into_iter().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
        if !body.is_empty() {
            cues.push(Cue { start_ms: start, end_ms: end, text: body.join("\n") });
        }
    }
    cues
}

/// `Dialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,{\i1}Hello\Nworld`: the times are the second and third field, the
/// words everything after the ninth comma.
fn parse_ass(text: &str) -> Vec<Cue> {
    let cue = |l: &str| {
        let f: Vec<&str> = l.strip_prefix("Dialogue:")?.splitn(10, ',').collect();
        // Hundredths of a second there.
        let at = |i: usize| vtt_time(&format!("{}0", f.get(i)?.trim()));
        let mut words = String::new();
        let mut styled = false;
        for c in f.get(9)?.replace("\\N", "\n").replace("\\n", " ").replace("\\h", " ").chars() {
            match c {
                '{' => styled = true,
                '}' => styled = false,
                c if !styled => words.push(c),
                _ => {}
            }
        }
        let words = words.trim().to_owned();
        (!words.is_empty()).then_some(Cue { start_ms: at(1)?, end_ms: at(2)?, text: words })
    };
    text.lines().filter_map(cue).collect()
}

/// `HH:MM:SS.mmm` or `MM:SS.mmm` → ms (a comma in SRT).
fn vtt_time(s: &str) -> Option<u64> {
    let (hms, ms) = s.split_once(['.', ','])?;
    let ms: u64 = ms.get(..3)?.parse().ok()?;
    let parts: Vec<u64> = hms.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let secs = match parts.as_slice() {
        [h, m, s] => h * 3600 + m * 60 + s,
        [m, s] => m * 60 + s,
        _ => return None,
    };
    Some(secs * 1000 + ms)
}

fn strip_tags(l: &str) -> String {
    let mut out = String::with_capacity(l.len());
    let mut in_tag = false;
    for c in l.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ")
}

/// Flattens rolling captions and fixes overlaps:
/// - a line already shown by the previous cue is dropped from this one (the "rolling" repeat), and a cue
///   that only repeats extends the previous one;
/// - a cue that ends after the next one starts is cut at that start;
/// - zero-length and empty cues are removed.
fn tidy(mut cues: Vec<Cue>) -> Vec<Cue> {
    cues.sort_by_key(|c| c.start_ms);
    let mut out: Vec<Cue> = Vec::with_capacity(cues.len());
    for c in cues {
        let prev_lines: Vec<&str> = out.last().map(|p: &Cue| p.text.lines().collect()).unwrap_or_default();
        let fresh: Vec<&str> = c.text.lines().filter(|l| !prev_lines.contains(l)).collect();
        if fresh.is_empty() {
            // Same text still on screen (YouTube's short "hold" cues): extend it instead of leaving a gap.
            if let Some(last) = out.last_mut() {
                last.end_ms = last.end_ms.max(c.end_ms);
            }
            continue;
        }
        out.push(Cue { text: fresh.join("\n"), ..c });
    }
    let starts: Vec<u64> = out.iter().map(|c| c.start_ms).skip(1).collect();
    for (c, next) in out.iter_mut().zip(starts) {
        if c.end_ms > next {
            c.end_ms = next;
        }
    }
    out.retain(|c| c.end_ms > c.start_ms);
    out
}

/// A timing line (`00:00:01,000 --> 00:00:02,000`, SRT's comma or VTT's dot): its start and end in ms.
fn timing(line: &str) -> Option<(u64, u64)> {
    let (a, b) = line.split_once("-->")?;
    let t = |x: &str| vtt_time(&x.trim().split(' ').next().unwrap_or("").replace(',', "."));
    Some((t(a)?, t(b)?))
}

/// Repairs an SRT whose cues ran together (no blank line between them, as some imported tracks have): every timing
/// line starts a cue of its own (the cue number before it is dropped), cues that end before they start are left
/// out, and the cues are numbered again. ffmpeg read such a file as one cue holding the next ones' timing lines, and
/// a cue ending before its start as 49 days long. `None` when the file is fine as it is.
pub fn repair_srt(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n");
    let mut cues: Vec<Cue> = Vec::new();
    let mut body: Vec<&str> = Vec::new();
    let mut current: Option<(u64, u64)> = None;
    let mut broken = false;
    let flush = |current: Option<(u64, u64)>, body: &mut Vec<&str>, cues: &mut Vec<Cue>| {
        while body.last().is_some_and(|l| l.trim().is_empty()) {
            body.pop();
        }
        if let Some((start_ms, end_ms)) = current {
            cues.push(Cue { start_ms, end_ms, text: body.join("\n") });
        }
        body.clear();
    };
    for line in text.lines() {
        if let Some(t) = timing(line) {
            // The cue number that belongs to this timing line.
            if body.last().is_some_and(|l| !l.trim().is_empty() && l.trim().chars().all(|c| c.is_ascii_digit())) {
                body.pop();
            }
            // No blank line before it: the cue before ran into this one.
            if current.is_some() && body.last().is_some_and(|l| !l.trim().is_empty()) {
                broken = true;
            }
            flush(current, &mut body, &mut cues);
            current = Some(t);
            continue;
        }
        body.push(line);
    }
    flush(current, &mut body, &mut cues);
    let before = cues.len();
    cues.retain(|c| c.end_ms > c.start_ms && !c.text.trim().is_empty());
    (broken || cues.len() != before).then(|| to_srt(&cues))
}

fn stamp(ms: u64, sep: char) -> String {
    format!("{:02}:{:02}:{:02}{sep}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub fn to_srt(cues: &[Cue]) -> String {
    let mut s = String::new();
    for (i, c) in cues.iter().enumerate() {
        // `-->` inside a cue reads as a timing line of its own (seen: a cue ending before it starts, which ffmpeg
        // takes as 49 days long); SRT has no escape for it either.
        s.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, stamp(c.start_ms, ','), stamp(c.end_ms, ','), c.text.replace("-->", "→")));
    }
    s
}

pub fn to_vtt(cues: &[Cue]) -> String {
    let mut s = String::from("WEBVTT\n\n");
    for c in cues {
        // `-->` inside a cue would end it early; WebVTT has no escape for it.
        s.push_str(&format!("{} --> {}\n{}\n\n", stamp(c.start_ms, '.'), stamp(c.end_ms, '.'), c.text.replace("-->", "→")));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_srt_and_ass() {
        let want = [Cue { start_ms: 1000, end_ms: 2500, text: "Hola\nmundo".into() }];
        let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hola</i>\r\nmundo\r\n\r\n";
        assert_eq!(parse(SourceFormat::from_ext("srt").expect("known"), srt).expect("srt"), want);
        let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\i1}Hola{\\i0}\\Nmundo\nDialogue: broken\n";
        assert_eq!(parse(SourceFormat::from_ext("ass").expect("known"), ass).expect("ass"), want);
    }

    #[test]
    fn json3_manual() {
        let j = r#"{"events":[{"tStartMs":0,"dDurationMs":10,"id":1,"wpWinPosId":1},
            {"tStartMs":1000,"dDurationMs":2000,"segs":[{"utf8":"Hello "},{"utf8":"world"}]},
            {"tStartMs":2500,"dDurationMs":1000,"segs":[{"utf8":"\n"}]},
            {"tStartMs":4000,"dDurationMs":1500,"segs":[{"utf8":"Second"}]}]}"#;
        let cues = parse(SourceFormat::Json3, j).expect("json3");
        assert_eq!(
            cues,
            vec![
                Cue { start_ms: 1000, end_ms: 3000, text: "Hello world".into() },
                Cue { start_ms: 4000, end_ms: 5500, text: "Second".into() },
            ]
        );
        assert_eq!(to_srt(&cues), "1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n2\n00:00:04,000 --> 00:00:05,500\nSecond\n\n");
        assert!(to_vtt(&cues).starts_with("WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nHello world"));
    }

    #[test]
    fn youtube_rolling_vtt() {
        let v = "WEBVTT\nKind: captions\nLanguage: en\n\n\
00:00:00.320 --> 00:00:02.550 align:start position:0%\n\
all<00:00:00.640><c> right</c><00:00:00.960><c> so</c>\n\n\
00:00:02.550 --> 00:00:02.560 align:start position:0%\n\
all right so\n \n\n\
00:00:02.560 --> 00:00:05.000 align:start position:0%\n\
all right so\nhere<00:00:03.000><c> we</c><c> are</c>\n";
        let cues = parse(SourceFormat::Vtt, v).expect("vtt");
        assert_eq!(
            cues,
            vec![
                Cue { start_ms: 320, end_ms: 2560, text: "all right so".into() },
                Cue { start_ms: 2560, end_ms: 5000, text: "here we are".into() },
            ]
        );
    }

    #[test]
    fn cues_that_ran_together_are_split_again() {
        let cues = vec![Cue { start_ms: 1000, end_ms: 2000, text: "a --> b".into() }];
        assert_eq!(to_srt(&cues).matches("-->").count(), 1, "an arrow in the text is not a timing line");
        // The 3Blue1Brown tracks from the import: the next cues inside one, the last one ending before its start.
        let old = "305\n00:16:32,820 --> 00:16:35,940\nNo debería\n309\n00:16:35,940 --> 00:16:37,000\nsiguiente\n\n\
                   679\n00:39:40,640 --> 00:39:41,700\nIt's subtle.\n680\n00:40:00,420 --> 00:39:41,700\n.\n\n";
        let fixed = repair_srt(old).expect("changed");
        assert_eq!(
            fixed,
            "1\n00:16:32,820 --> 00:16:35,940\nNo debería\n\n2\n00:16:35,940 --> 00:16:37,000\nsiguiente\n\n\
             3\n00:39:40,640 --> 00:39:41,700\nIt's subtle.\n\n"
        );
        assert_eq!(repair_srt(&fixed), None, "a good file is left alone");
        // The VTT reader splits them the same way.
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\none\n2\n00:00:02.000 --> 00:00:03.000\ntwo\n";
        let c = parse(SourceFormat::Vtt, vtt).expect("parse");
        assert_eq!(c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["one", "two"]);
    }

    #[test]
    fn overlaps_and_bad_input() {
        let cues = tidy(vec![Cue { start_ms: 0, end_ms: 5000, text: "a".into() }, Cue { start_ms: 2000, end_ms: 3000, text: "b".into() }]);
        assert_eq!(cues[0].end_ms, 2000);
        assert!(parse(SourceFormat::Json3, "not json").is_err());
        assert_eq!(SourceFormat::from_ext("srv3"), None);
        assert_eq!(vtt_time("01:02.345"), Some(62_345));
    }
}

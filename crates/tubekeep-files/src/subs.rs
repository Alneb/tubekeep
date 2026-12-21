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
    Vtt,
}

impl SourceFormat {
    pub fn from_ext(ext: &str) -> Option<SourceFormat> {
        match ext {
            "json3" => Some(SourceFormat::Json3),
            "vtt" => Some(SourceFormat::Vtt),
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
            if l.trim().is_empty() {
                break;
            }
            body.push(strip_tags(l));
            lines.next();
        }
        let body: Vec<String> = body.into_iter().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
        if !body.is_empty() {
            cues.push(Cue { start_ms: start, end_ms: end, text: body.join("\n") });
        }
    }
    cues
}

/// `HH:MM:SS.mmm` or `MM:SS.mmm` → ms.
fn vtt_time(s: &str) -> Option<u64> {
    let (hms, ms) = s.split_once('.')?;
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

/// An SRT written before [`to_srt`] escaped `-->`: every `-->` after a cue's own timing line becomes `→`. `None`
/// when there is nothing to change.
pub fn repair_srt(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n");
    let mut changed = false;
    let blocks: Vec<String> = text
        .split("\n\n")
        .map(|b| {
            let mut timing_seen = false;
            b.lines()
                .map(|l| {
                    if l.contains("-->") {
                        if !timing_seen {
                            timing_seen = true;
                            return l.to_owned();
                        }
                        changed = true;
                        return l.replace("-->", "→");
                    }
                    l.to_owned()
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect();
    changed.then(|| blocks.join("\n\n"))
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
    fn an_arrow_inside_a_cue_is_not_a_timing_line() {
        let cues = vec![Cue { start_ms: 1000, end_ms: 2000, text: "subtle.\n680\n00:40:00,420 --> 00:39:41,700\n.".into() }];
        let srt = to_srt(&cues);
        assert_eq!(srt.matches("-->").count(), 1, "{srt}");
        // A file written before the fix (the 3Blue1Brown one) is repaired; a good one is left alone.
        let old = "679\n00:39:40,640 --> 00:39:41,700\nIt's actually very subtle.\n680\n00:40:00,420 --> 00:39:41,700\n.\n\n";
        let fixed = repair_srt(old).expect("changed");
        assert_eq!(fixed.matches("-->").count(), 1);
        assert!(fixed.contains("00:40:00,420 → 00:39:41,700"));
        assert_eq!(repair_srt(&fixed), None);
        assert_eq!(repair_srt(&srt), None);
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

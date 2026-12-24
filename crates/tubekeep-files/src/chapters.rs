//! SponsorBlock segments written into the media file as chapters (merged with YouTube's own), and as a Kodi/mpv
//! `<stem>.edl` skip list beside it, so Jellyfin, VLC, Kodi and mpv see them too.
//!
//! The file is rewritten by ffmpeg beside itself (`-c copy`: nothing is re-encoded), checked with ffprobe (the same
//! streams, the same length, the chapters there) and only then swapped in, keeping the original's modification
//! time. Anything wrong leaves the original as it was.

use crate::player::Chapter;
use crate::{Entry, Library};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tubekeep_core::watch::{SbAction, SbCategory};

/// One SponsorBlock segment as the file gets it: the chapter's title and, for the `.edl`, Kodi's action
/// (`Some(3)`: a commercial break, which Kodi offers to skip; `None`: not in the skip list).
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub title: String,
    pub start_s: f64,
    pub end_s: f64,
    pub edl_action: Option<u8>,
}

/// Pieces shorter than this (a chapter's sliver left between two segments) are not kept as chapters.
const MIN_PIECE_S: f64 = 0.5;

/// The chapters a file gets: YouTube's chapters with every segment cut out of them as a chapter of its own
/// (titled as the segment says). Overlapping segments: the earlier one keeps the overlap. With no YouTube chapters,
/// the parts between segments are untitled chapters. Points (start == end) are not chapters.
pub fn merge(youtube: &[Chapter], segments: &[Span], duration_s: f64) -> Vec<Chapter> {
    let end_of_video = if duration_s > 0.0 { duration_s } else { youtube.iter().map(|c| c.end_s).fold(0.0, f64::max) };
    let mut segs: Vec<Span> = segments
        .iter()
        .filter(|s| s.end_s > s.start_s)
        .map(|s| Span { start_s: s.start_s.max(0.0), end_s: s.end_s.min(end_of_video), ..s.clone() })
        .filter(|s| s.end_s - s.start_s >= MIN_PIECE_S)
        .collect();
    segs.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    let mut clipped: Vec<Span> = Vec::new();
    for mut s in segs {
        if let Some(prev) = clipped.last() {
            s.start_s = s.start_s.max(prev.end_s);
        }
        if s.end_s - s.start_s >= MIN_PIECE_S {
            clipped.push(s);
        }
    }
    let base: Vec<Chapter> =
        if youtube.is_empty() { vec![Chapter { start_s: 0.0, end_s: end_of_video, title: String::new() }] } else { youtube.to_vec() };
    // Every boundary, then each piece between two: a segment's when inside one, else its chapter's.
    let mut cuts: Vec<f64> =
        base.iter().flat_map(|c| [c.start_s, c.end_s]).chain(clipped.iter().flat_map(|s| [s.start_s, s.end_s])).collect();
    cuts.push(0.0);
    cuts.push(end_of_video);
    cuts.retain(|t| (0.0..=end_of_video).contains(t));
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    #[derive(PartialEq, Clone, Copy)]
    enum From {
        Seg(usize),
        Ch(usize),
        Gap,
    }
    let mut out: Vec<(From, Chapter)> = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let mid = (a + b) / 2.0;
        let from = if let Some(i) = clipped.iter().position(|s| s.start_s <= mid && mid < s.end_s) {
            From::Seg(i)
        } else if let Some(j) = base.iter().position(|c| c.start_s <= mid && mid < c.end_s) {
            From::Ch(j)
        } else {
            From::Gap
        };
        let title = match from {
            From::Seg(i) => clipped[i].title.clone(),
            From::Ch(j) => base[j].title.clone(),
            From::Gap => String::new(),
        };
        match out.last_mut() {
            Some((f, c)) if *f == from => c.end_s = b,
            _ => out.push((from, Chapter { start_s: a, end_s: b, title })),
        }
    }
    // A sliver too short to be a chapter goes to the piece before it (or after it, at the start).
    let mut chapters: Vec<Chapter> = Vec::new();
    for (from, c) in out {
        let short = c.end_s - c.start_s < MIN_PIECE_S && !matches!(from, From::Seg(_));
        match chapters.last_mut() {
            Some(prev) if short => prev.end_s = c.end_s,
            _ => chapters.push(c),
        }
    }
    if chapters.len() > 1 && chapters[0].end_s - chapters[0].start_s < MIN_PIECE_S {
        let first = chapters.remove(0);
        chapters[0].start_s = first.start_s;
    }
    chapters
}

/// The `.edl` text: `start end action` per segment in the skip list, seconds with two decimals.
pub fn edl(segments: &[Span]) -> String {
    let mut s: Vec<&Span> = segments.iter().filter(|s| s.edl_action.is_some() && s.end_s > s.start_s).collect();
    s.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    s.iter().map(|s| format!("{:.2}\t{:.2}\t{}\n", s.start_s, s.end_s, s.edl_action.unwrap_or(3))).collect()
}

/// ffmpeg's metadata file with these chapters (milliseconds).
fn ffmetadata(chapters: &[Chapter]) -> String {
    let esc = |t: &str| {
        let mut o = String::with_capacity(t.len());
        for ch in t.chars() {
            if matches!(ch, '=' | ';' | '#' | '\\' | '\n') {
                o.push('\\');
            }
            o.push(ch);
        }
        o
    };
    let mut s = String::from(";FFMETADATA1\n");
    for c in chapters {
        let (a, b) = ((c.start_s * 1000.0).round() as i64, (c.end_s * 1000.0).round() as i64);
        s.push_str(&format!("[CHAPTER]\nTIMEBASE=1/1000\nSTART={a}\nEND={b}\ntitle={}\n", esc(&c.title)));
    }
    s
}

/// What ffprobe says about a media file.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Probe {
    /// Video and audio streams (a cover picture not counted).
    pub av: usize,
    pub subtitles: usize,
    /// Matroska attachments (cover, info.json).
    pub attachments: usize,
    /// Cover pictures stored as a video stream (MP4's way).
    pub pictures: usize,
    pub duration: f64,
    /// The longest video or audio stream (a subtitle cue timed past the end makes the container longer), when
    /// the file says; else [`duration`](Self::duration).
    pub av_duration: f64,
    pub chapters: usize,
    /// The file has a title tag (the metadata went in).
    pub titled: bool,
}

/// Reads a file's streams, length, chapters and tags with ffprobe.
pub fn probe(path: &Path) -> Result<Probe, String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,duration:stream_disposition=attached_pic:stream_tags=DURATION:format=duration:format_tags=title",
        ])
        .args(["-show_chapters", "-of", "json"])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe could not run: {e}"))?;
    if !out.status.success() {
        return Err(format!("ffprobe: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("ffprobe's answer: {e}"))?;
    let mut p = Probe::default();
    for st in v.get("streams").and_then(serde_json::Value::as_array).into_iter().flatten() {
        let pic = st.pointer("/disposition/attached_pic").and_then(serde_json::Value::as_i64) == Some(1);
        match st.get("codec_type").and_then(serde_json::Value::as_str).unwrap_or("") {
            "video" if pic => p.pictures += 1,
            "video" | "audio" => {
                p.av += 1;
                // MP4 gives the stream's duration; Matroska a DURATION tag ("00:12:50.441000000").
                let d = st
                    .get("duration")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|d| d.parse::<f64>().ok())
                    .or_else(|| st.pointer("/tags/DURATION").and_then(serde_json::Value::as_str).and_then(hms_seconds));
                p.av_duration = p.av_duration.max(d.unwrap_or(0.0));
            }
            "subtitle" => p.subtitles += 1,
            "attachment" => p.attachments += 1,
            _ => {}
        }
    }
    p.duration = v.pointer("/format/duration").and_then(serde_json::Value::as_str).and_then(|d| d.parse().ok()).unwrap_or(0.0);
    if p.av_duration <= 0.0 {
        p.av_duration = p.duration;
    }
    p.chapters = v.get("chapters").and_then(serde_json::Value::as_array).map_or(0, Vec::len);
    p.titled = v.pointer("/format/tags/title").is_some() || v.pointer("/format/tags/TITLE").is_some();
    Ok(p)
}

/// `HH:MM:SS.fraction` → seconds.
fn hms_seconds(t: &str) -> Option<f64> {
    let mut parts = t.trim().split(':').rev();
    let s: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next().map_or(Ok(0.0), str::parse).ok()?;
    let h: f64 = parts.next().map_or(Ok(0.0), str::parse).ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

/// Bytes free on the file system holding `dir` (`df`, which every image has).
pub fn free_bytes(dir: &Path) -> Option<u64> {
    let out = Command::new("df").arg("-Pk").arg(dir).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let kib: u64 = text.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()?;
    Some(kib * 1024)
}

/// How the rewrite is run: `ionice -c 3` (the disk's idle time only) when the system has it, and at the lowest
/// CPU priority.
#[derive(Debug, Clone, Copy, Default)]
pub struct Gentle {
    pub ionice: bool,
    /// Lowest CPU priority (and idle I/O with `ionice`); off for [`Gentle::full`].
    pub nice: bool,
}

impl Gentle {
    /// Looks once whether `ionice` works here.
    pub fn detect() -> Gentle {
        let ok = Command::new("ionice").args(["-c", "3", "true"]).output().is_ok_and(|o| o.status.success());
        Gentle { ionice: ok, nice: true }
    }
    /// At normal priority: the download's own rewrite, which the next video waits for.
    pub fn full() -> Gentle {
        Gentle { ionice: false, nice: false }
    }
    fn command(self) -> Command {
        let mut c = if !self.nice {
            Command::new("ffmpeg")
        } else if self.ionice {
            let mut c = Command::new("ionice");
            c.args(["-c", "3", "nice", "-n", "19", "ffmpeg"]);
            c
        } else {
            let mut c = Command::new("nice");
            c.args(["-n", "19", "ffmpeg"]);
            c
        };
        c.args(["-nostdin", "-loglevel", "error", "-y"]);
        c
    }
}

/// The start of the error when the disk is too full for a copy (the job waits longer then).
pub const NO_SPACE: &str = "not enough free space for a copy";

/// The start of the error when the file shares its data with another name (a hard link, as the TubeArchivist
/// import makes): a rewrite would store it twice, so it is left as it is until the other copy is gone.
pub const SHARED: &str = "the file shares its data with another copy (a hard link)";

/// Whether the file at `path` has other names (hard links): rewriting it would not free the old data.
pub fn shared(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).is_ok_and(|m| m.nlink() > 1)
}

/// Containers that carry chapters and are rewritten. Audio files and the rest are left alone.
pub fn takes_chapters(ext: &str) -> bool {
    matches!(ext, "mkv" | "mp4" | "m4v" | "mov" | "webm")
}

/// Whether ffmpeg refused the video or audio packets themselves while copying them into the new container (the
/// Matroska writer re-reads VP9/AV1/Opus packets that some MP4s hold in a form it rejects; the file still plays).
/// Trying again changes nothing; copying into the file's own container usually works.
pub fn stream_data_refused(error: &str) -> bool {
    [
        "Error when reformatting data of a packet",
        "Error parsing the packet header",
        "Failed to parse temporal unit",
        "Failed to read frame header",
        "Error applying bitstream filters",
    ]
    .iter()
    .any(|m| error.contains(m))
}

/// The container a file ends in: MKV for an MP4 (or MOV) when the settings say MKV; otherwise its own.
pub fn target_ext(src: &str, container: tubekeep_core::Container) -> String {
    match (src, container) {
        ("mp4" | "m4v" | "mov", tubekeep_core::Container::Mkv) => "mkv".into(),
        _ => src.into(),
    }
}

/// SponsorBlock's segments as chapters get them: titled as yt-dlp titles them (`[SponsorBlock]: Sponsor`), and in
/// the `.edl` those the player skips by default (as a commercial break, which Kodi offers to skip). Highlights (a
/// point, not a range) are left out.
pub fn sponsor_spans(segments: impl IntoIterator<Item = (SbCategory, f64, f64)>) -> Vec<Span> {
    segments
        .into_iter()
        .filter(|(c, a, b)| *c != SbCategory::PoiHighlight && b > a)
        .map(|(c, start_s, end_s)| Span {
            title: format!("[SponsorBlock]: {}", category_name(c)),
            start_s,
            end_s,
            edl_action: (c.default_action() == SbAction::Skip).then_some(3),
        })
        .collect()
}

fn category_name(c: SbCategory) -> &'static str {
    match c {
        SbCategory::Sponsor => "Sponsor",
        SbCategory::Selfpromo => "Self-promotion",
        SbCategory::Interaction => "Interaction reminder",
        SbCategory::Intro => "Intro",
        SbCategory::Outro => "Outro",
        SbCategory::Preview => "Preview",
        SbCategory::MusicOfftopic => "Non-music section",
        SbCategory::PoiHighlight => "Highlight",
        SbCategory::Filler => "Filler",
    }
}

/// What a file is brought to.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The container it ends in (`mkv`, or its own).
    pub ext: String,
    pub chapters: Vec<Chapter>,
    /// The subtitle sidecars go inside (replacing the subtitles inside). Off: the ones inside stay.
    pub subtitles: bool,
    /// Title, channel, date, description and link as tags; in an MKV the cover and the info.json attached.
    pub metadata: bool,
}

/// The subtitle sidecars that go inside: people's first, then automatic ones; the live chat left out.
fn subtitle_inputs(entry: &Entry, dir: &Path, ext: &str) -> Vec<(String, String, PathBuf)> {
    let sidecar = if ext == "webm" { "vtt" } else { "srt" };
    let mut tracks: Vec<&crate::SubtitleFile> = entry.subtitles.iter().filter(|t| t.lang != "live_chat").collect();
    tracks.sort_by_key(|t| t.auto);
    tracks
        .into_iter()
        .map(|t| {
            let lang = t.lang.split(['-', '_']).next().unwrap_or(&t.lang).to_owned();
            let title = if t.auto { format!("{} (auto)", t.lang) } else { t.lang.clone() };
            (lang, title, dir.join(format!("{}.{}.{sidecar}", entry.stem, t.label())))
        })
        .filter(|(_, _, p)| p.is_file() && crate::embeddable(p))
        .collect()
}

impl Library {
    /// The media file of a video.
    pub fn media_path(&self, channel_dir: &str, stem: &str, ext: &str) -> PathBuf {
        self.root.join(channel_dir).join(format!("{stem}.{ext}"))
    }

    /// Whether the file already is what `plan` asks, read from the file itself (for files no pass has recorded).
    pub fn conforms(&self, entry: &Entry, plan: &Plan) -> Result<bool, String> {
        let Some(ext) = entry.media_ext.as_deref() else { return Ok(true) };
        if ext != plan.ext {
            return Ok(false);
        }
        let dir = self.root.join(&entry.channel_dir);
        let p = probe(&dir.join(format!("{}.{ext}", entry.stem)))?;
        Ok((!plan.subtitles || p.subtitles == subtitle_inputs(entry, &dir, ext).len())
            && (!plan.metadata || p.titled)
            && (plan.chapters.len() <= 1 || p.chapters == plan.chapters.len()))
    }

    /// Rewrites the video's media file as `plan` says, in one pass and without re-encoding: beside itself, checked
    /// with ffprobe (the same video and audio, the same length, the subtitles and chapters asked for), then swapped
    /// in with the original's modification time. A new container replaces the old file (`.mp4` → `.mkv`). On any
    /// problem the original stays as it was and the error says why. `reserve`: free bytes that must be left after
    /// the copy. Returns the extension the file has now.
    ///
    /// `progress(written, total)` hears about twice a second how far the copy is; when it answers false, ffmpeg is
    /// stopped and the original stays.
    pub fn conform(
        &self,
        entry: &Entry,
        plan: &Plan,
        gentle: Gentle,
        reserve: u64,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<String, String> {
        let Some(src) = entry.media_ext.as_deref() else { return Err("no media file".into()) };
        if !takes_chapters(src) || !takes_chapters(&plan.ext) {
            return Err(format!("a .{src} file is left as it is"));
        }
        let out_ext = plan.ext.as_str();
        let dir = self.root.join(&entry.channel_dir);
        let stem = &entry.stem;
        let media = dir.join(format!("{stem}.{src}"));
        let target = dir.join(format!("{stem}.{out_ext}"));
        // Hidden: a media server watching the folder skips dot files. By another name it took the copy for a new video,
        // and failed on it when the copy was gone.
        let tmp = dir.join(format!(".{stem}.conform-tmp.{out_ext}"));
        let meta = dir.join(format!(".{stem}.conform-tmp.txt"));
        let info_tmp = dir.join(format!(".{stem}.conform-tmp.info.json"));
        // Copies left by a stop in the middle; without the dot, by a version before 1.2.2.
        let _ = fs::remove_file(&tmp);
        let _ = fs::remove_file(dir.join(format!("{stem}.conform-tmp.{out_ext}")));
        let original = fs::metadata(&media).map_err(|e| format!("{}: {e}", media.display()))?;
        // The swap below replaces this name only: with another name on the same data (TubeArchivist's folder after
        // an import by hard links), nothing would be freed and the library would grow by the file's whole size.
        if shared(&media) {
            return Err(format!("{SHARED}; left as it is so the disk does not hold it twice"));
        }
        if let Some(free) = free_bytes(&dir)
            && free < original.len().saturating_add(reserve)
        {
            return Err(format!("{NO_SPACE} ({} MiB free, {} MiB needed)", free >> 20, (original.len() + reserve) >> 20));
        }
        let before = probe(&media)?;
        let mkv = out_ext == "mkv";
        let subs = if plan.subtitles {
            // Sidecars whose cues ran together are repaired first (here, where the file is rewritten anyway).
            for t in entry.subtitles.iter() {
                let sidecar = if out_ext == "webm" { "vtt" } else { "srt" };
                crate::repair_sidecar(&dir.join(format!("{stem}.{}.{sidecar}", t.label())));
            }
            subtitle_inputs(entry, &dir, out_ext)
        } else {
            Vec::new()
        };
        let cover = dir.join(format!("{stem}{}", crate::names::THUMB_SUFFIX));
        let info_zst = dir.join(format!("{stem}.info.json.zst"));
        // A cover picture is never copied as a stream (ffmpeg would make a copied cover a second video track in an
        // MKV): the cover file beside the video is attached again instead, so a file that had one keeps it.
        let attach_cover = mkv && (plan.metadata || before.pictures > 0) && cover.is_file();
        let pictures_kept = if mkv { usize::from(attach_cover) } else { before.pictures };
        let attach_info = mkv
            && plan.metadata
            && before.attachments == 0
            && fs::File::open(&info_zst)
                .ok()
                .and_then(|f| zstd::decode_all(f).ok())
                .is_some_and(|bytes| fs::write(&info_tmp, bytes).is_ok());
        fs::write(&meta, ffmetadata(&plan.chapters)).map_err(|e| format!("{}: {e}", meta.display()))?;

        let sub_codec = match out_ext {
            "mkv" => "srt",
            "webm" => "webvtt",
            _ => "mov_text",
        };
        let result = (|| {
            // One ffmpeg run with these subtitle sidecars; `Err` carries ffmpeg's own words.
            let mut run = |subs: &[(String, String, PathBuf)]| -> Result<(), String> {
                let mut c = gentle.command();
                c.arg("-i").arg(&media).args(["-f", "ffmetadata", "-i"]).arg(&meta);
                for (_, _, p) in subs {
                    crate::sub_input(&mut c, p);
                }
                // Video (not a cover picture), audio and attachments always; the subtitles inside unless the
                // sidecars replace them. Other data streams (an MP4's timecode track) stay out of an MKV.
                if mkv {
                    c.args(["-map", "0:V?", "-map", "0:a?", "-map", "0:t?"]);
                    if !plan.subtitles {
                        c.args(["-map", "0:s?"]);
                    }
                } else {
                    c.args(["-map", "0"]);
                    if plan.subtitles {
                        c.args(["-map", "-0:s"]);
                    }
                }
                for i in 0..subs.len() {
                    c.args(["-map", &(i + 2).to_string()]);
                }
                c.args(["-map_metadata", "0", "-map_chapters", "1", "-c", "copy", "-c:s", sub_codec]);
                let first_new_sub = if plan.subtitles { 0 } else { before.subtitles };
                for (i, (lang, title, _)) in subs.iter().enumerate() {
                    c.args([format!("-metadata:s:s:{}", first_new_sub + i), format!("language={lang}")]);
                    c.args([format!("-metadata:s:s:{}", first_new_sub + i), format!("title={title}")]);
                }
                if plan.metadata {
                    let i = &entry.info;
                    // An own video has no page to point to; its own comment tag, if any, stays.
                    let link = i.id.youtube().map(|y| tubekeep_ytdlp::watch_url(&y)).unwrap_or_default();
                    let mut tag = |k: &str, v: &str| {
                        if !v.is_empty() {
                            c.arg("-metadata").arg(format!("{k}={v}"));
                        }
                    };
                    tag("title", &i.title);
                    tag("artist", &i.channel_name);
                    tag("date", &i.upload_date.clone().unwrap_or_default().replace('-', ""));
                    tag("description", &i.description);
                    tag("synopsis", &i.description);
                    tag("comment", &link);
                    tag("purl", &link);
                }
                let mut n = before.attachments;
                for (on, path, name, mime) in
                    [(attach_cover, &cover, "cover.jpg", "image/jpeg"), (attach_info, &info_tmp, "info.json", "application/json")]
                {
                    if on {
                        c.arg("-attach").arg(path);
                        c.args([format!("-metadata:s:t:{n}"), format!("mimetype={mime}")]);
                        c.args([format!("-metadata:s:t:{n}"), format!("filename={name}")]);
                        n += 1;
                    }
                }
                c.arg(&tmp);
                let out =
                    crate::output_watched(&mut c, &tmp, original.len(), progress).map_err(|e| format!("ffmpeg could not run: {e}"))?;
                if !out.status.success() {
                    return Err(format!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).trim()));
                }
                Ok(())
            };
            // A subtitle ffmpeg cannot read must not keep the video itself from being updated: when the run fails,
            // each sidecar is tried alone, the ones that fail stay sidecars only, and the run is made again.
            let mut subs = subs.clone();
            if let Err(e) = run(&subs) {
                let readable: Vec<_> = subs.iter().filter(|(_, _, p)| crate::sub_converts(p, sub_codec)).cloned().collect();
                if readable.len() == subs.len() {
                    return Err(e);
                }
                for (_, _, p) in subs.iter().filter(|t| !readable.contains(t)) {
                    eprintln!("[files] {stem}: {} stays beside the video only: ffmpeg cannot read it", p.display());
                }
                subs = readable;
                run(&subs)?;
            }
            let after = probe(&tmp)?;
            let want_subs = if plan.subtitles { subs.len() } else { before.subtitles };
            let want_chapters = plan.chapters.len();
            if after.av != before.av
                || after.pictures < pictures_kept
                || !same_length(before.av_duration, after.av_duration)
                || after.subtitles != want_subs
                || (want_chapters > 1 && after.chapters != want_chapters)
            {
                return Err(format!(
                    "the copy is not what was asked ({} video/audio streams, {:.1} s, {} subtitles, {} chapters; wanted {}, {:.1} s, {want_subs}, {want_chapters}); original kept",
                    after.av, after.av_duration, after.subtitles, after.chapters, before.av, before.av_duration
                ));
            }
            if let Ok(m) = original.modified() {
                let _ = fs::File::options().write(true).open(&tmp).and_then(|f| f.set_modified(m));
            }
            fs::rename(&tmp, &target).map_err(|e| format!("{}: {e}", target.display()))?;
            if target != media {
                // The new file is in place: the old container goes (its name is the only thing different).
                fs::remove_file(&media).map_err(|e| format!("the new {out_ext} is in place, but the old file stays: {e}"))?;
            }
            Ok(out_ext.to_owned())
        })();
        let _ = fs::remove_file(&meta);
        let _ = fs::remove_file(&info_tmp);
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    /// Writes `<stem>.edl` (or removes it when there is nothing to skip). Returns whether the file changed.
    pub fn write_edl(&self, channel_dir: &str, stem: &str, segments: &[Span]) -> Result<bool, String> {
        let path = self.root.join(channel_dir).join(format!("{stem}.edl"));
        let text = edl(segments);
        let old = fs::read_to_string(&path).ok();
        if text.is_empty() {
            return match old {
                Some(_) => fs::remove_file(&path).map(|()| true).map_err(|e| format!("{}: {e}", path.display())),
                None => Ok(false),
            };
        }
        if old.as_deref() == Some(text.as_str()) {
            return Ok(false);
        }
        fs::write(&path, text).map(|()| true).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// Is a stream-copied file as long as its original? Shorter by more than a second means something was cut off.
/// Somewhat longer is normal: an MP4's edit list (a trimmed start, an audio priming delay) is not carried into MKV,
/// so the container reports the streams' full length (seen: 199.0 s → 200.3 s).
fn same_length(before: f64, after: f64) -> bool {
    after >= before - 1.0 && after <= before * 1.02 + 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_durations_in_matroska_tags() {
        assert_eq!(hms_seconds("00:12:50.441000000"), Some(770.441));
        assert_eq!(hms_seconds("01:00:00.5"), Some(3600.5));
        assert_eq!(hms_seconds("nonsense"), None);
    }

    #[test]
    fn a_copy_may_come_out_a_little_longer_never_shorter() {
        assert!(same_length(199.0, 200.3), "an MP4 edit list dropped in MKV");
        assert!(same_length(3600.0, 3600.4));
        assert!(!same_length(199.0, 150.0), "cut off");
        assert!(!same_length(199.0, 197.5), "shorter by more than a second");
        assert!(!same_length(199.0, 400.0), "twice as long is not the same video");
    }

    fn ch(a: f64, b: f64, t: &str) -> Chapter {
        Chapter { start_s: a, end_s: b, title: t.into() }
    }
    fn seg(a: f64, b: f64, t: &str) -> Span {
        Span { title: t.into(), start_s: a, end_s: b, edl_action: Some(3) }
    }
    fn titles(c: &[Chapter]) -> Vec<(f64, f64, &str)> {
        c.iter().map(|c| (c.start_s, c.end_s, c.title.as_str())).collect()
    }

    #[test]
    fn segments_are_cut_out_of_youtubes_chapters() {
        let yt = [ch(0.0, 60.0, "Intro"), ch(60.0, 300.0, "Main")];
        let m = merge(&yt, &[seg(50.0, 70.0, "Sponsor")], 300.0);
        assert_eq!(titles(&m), [(0.0, 50.0, "Intro"), (50.0, 70.0, "Sponsor"), (70.0, 300.0, "Main")]);
    }

    #[test]
    fn without_chapters_the_rest_is_untitled_and_overlaps_go_to_the_first() {
        let m = merge(&[], &[seg(10.0, 30.0, "Sponsor"), seg(20.0, 40.0, "Self-promotion"), seg(100.0, 100.0, "Highlight")], 120.0);
        assert_eq!(titles(&m), [(0.0, 10.0, ""), (10.0, 30.0, "Sponsor"), (30.0, 40.0, "Self-promotion"), (40.0, 120.0, "")]);
    }

    #[test]
    fn slivers_join_their_neighbour_and_segments_stay_inside_the_video() {
        let m = merge(&[ch(0.0, 10.2, "A"), ch(10.2, 100.0, "B")], &[seg(0.0, 10.0, "Intro"), seg(95.0, 130.0, "Outro")], 100.0);
        assert_eq!(titles(&m), [(0.0, 10.2, "Intro"), (10.2, 95.0, "B"), (95.0, 100.0, "Outro")]);
    }

    #[test]
    fn edl_lists_only_what_is_skipped() {
        let mut quiet = seg(5.0, 8.0, "Filler");
        quiet.edl_action = None;
        assert_eq!(edl(&[seg(70.5, 80.0, "Sponsor"), quiet, seg(1.0, 2.0, "Intro")]), "1.00\t2.00\t3\n70.50\t80.00\t3\n");
    }

    #[test]
    fn metadata_escapes_titles() {
        assert!(ffmetadata(&[ch(0.0, 1.5, "a=b; #c")]).contains("START=0\nEND=1500\ntitle=a\\=b\\; \\#c\n"));
    }
}

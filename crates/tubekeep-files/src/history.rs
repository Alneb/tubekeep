//! What a refresh changed, kept on disk (docs/LAYOUT.md, "History"):
//!
//! - `<stem>.history.jsonl` — append-only, one line per refresh that **changed** something: the date and,
//!   per changed field, the old and the new value. A refresh that found nothing new writes nothing.
//! - `<stem>.was-<stamp>.info.json.zst` — the complete previous `info.json`, kept whenever a refresh with
//!   new metadata replaced it (the log says what changed; the snapshot keeps everything else as it was).
//! - `<stem>.was-<stamp>.thumb.<ext>` — the previous thumbnail, when YouTube serves a different one.
//!
//! The index reads availability from here: the last availability change in the log is newer than
//! `info.json` whenever the two disagree (a gone video cannot be probed, so its `info.json` is not rewritten).

use crate::{Entry, FilesError, Library, Notes, io_err, nfo, write_atomic, write_zst};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tubekeep_core::Availability;
use tubekeep_core::watch::SbCategory;
use tubekeep_ytdlp::VideoInfo;

/// Old and new value of one field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change<T> {
    pub was: T,
    pub now: T,
}

impl<T: PartialEq + Clone> Change<T> {
    fn of(was: &T, now: &T) -> Option<Change<T>> {
        (was != now).then(|| Change { was: was.clone(), now: now.clone() })
    }
}

/// Every field a refresh watches. A field is `Some` only when it changed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Changes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Change<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Change<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Change<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability: Option<Change<Availability>>,
    /// The previous thumbnail's file name (`<stem>.was-<stamp>.thumb.<ext>`), when it was replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    /// Subtitle tracks YouTube now serves differently: the files the old versions were kept as
    /// (`<stem>.was-<stamp>.<label>.<ext>.zst`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<Vec<String>>,
    /// SponsorBlock segments that appeared or went away (votes moving are not a change).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sponsorblock: Option<SegmentsChange>,
}

/// One SponsorBlock segment as the history keeps it: what it covers, not its votes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub category: SbCategory,
    pub start_s: f64,
    pub end_s: f64,
}

impl Span {
    /// Tenths of a second: the same segment reported as 61.5 and 61.50001 is one segment.
    fn key(&self) -> (SbCategory, i64, i64) {
        #[allow(clippy::cast_possible_truncation)]
        let t = |s: f64| (s * 10.0).round() as i64;
        (self.category, t(self.start_s), t(self.end_s))
    }
}

/// Segments in the new list and not the old one (`added`), and the other way round (`removed`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SegmentsChange {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<Span>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<Span>,
}

impl SegmentsChange {
    /// `None` when both lists cover the same spans (order and votes do not count).
    pub fn of(was: &[Span], now: &[Span]) -> Option<SegmentsChange> {
        let missing = |from: &[Span], other: &[Span]| -> Vec<Span> {
            from.iter().filter(|s| !other.iter().any(|o| o.key() == s.key())).copied().collect()
        };
        let change = SegmentsChange { added: missing(now, was), removed: missing(was, now) };
        (!change.added.is_empty() || !change.removed.is_empty()).then_some(change)
    }
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.names().is_empty()
    }

    /// The changed fields' names, for log lines and events.
    pub fn names(&self) -> Vec<&'static str> {
        let Changes { title, description, tags, availability, thumbnail, subtitles, sponsorblock } = self;
        [
            (title.is_some(), "title"),
            (description.is_some(), "description"),
            (tags.is_some(), "tags"),
            (availability.is_some(), "availability"),
            (thumbnail.is_some(), "thumbnail"),
            (subtitles.is_some(), "subtitles"),
            (sponsorblock.is_some(), "sponsorblock"),
        ]
        .into_iter()
        .filter_map(|(changed, name)| changed.then_some(name))
        .collect()
    }

    /// Title, description and tags: the fields that live in `info.json` and the `.nfo`.
    fn touches_metadata(&self) -> bool {
        self.title.is_some() || self.description.is_some() || self.tags.is_some()
    }
}

/// One line of `<stem>.history.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryLine {
    /// RFC 3339, UTC.
    pub at: String,
    pub changes: Changes,
    /// `<stem>.was-<stamp>.info.json.zst` holds the info.json this refresh replaced, when it replaced one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
}

/// What a refresh learned about a video.
#[derive(Debug, Clone)]
pub enum Fresh<'a> {
    /// yt-dlp returned the metadata; `thumbnail` is the image YouTube serves now, with its extension,
    /// when it could be fetched.
    Metadata { json: &'a Value, thumbnail: Option<(Vec<u8>, String)> },
    /// YouTube no longer serves the video (already confirmed by the caller): only availability changes.
    Gone(Availability),
}

/// Keys of `info.json` that describe the file tubekeep downloaded, not the video: a refresh keeps the old
/// values, so the current `info.json` still matches the media on disk.
const DOWNLOAD_KEYS: &[&str] = &[
    "_tubekeep_source",
    "requested_downloads",
    "requested_formats",
    "requested_subtitles",
    "format",
    "format_id",
    "format_note",
    "ext",
    "width",
    "height",
    "resolution",
    "fps",
    "vcodec",
    "acodec",
    "dynamic_range",
    "tbr",
    "vbr",
    "abr",
    "asr",
    "audio_channels",
    "filesize_approx",
    "filename",
    "_filename",
];

/// Takes those keys out: metadata of a video whose file came from somewhere else says nothing about that file.
pub fn forget_download(json: &mut Value) {
    if let Some(o) = json.as_object_mut() {
        o.retain(|k, _| !DOWNLOAD_KEYS.contains(&k.as_str()) && !matches!(k.as_str(), "comments" | "formats"));
    }
}

/// `2027-01-03T12:00:00.123Z` → `20270103T120000Z` (sortable, no `:` in file names).
pub(crate) fn stamp(at: &str) -> String {
    at.parse::<jiff::Timestamp>()
        .map(|t| t.strftime("%Y%m%dT%H%M%SZ").to_string())
        .unwrap_or_else(|_| at.chars().filter(char::is_ascii_alphanumeric).collect())
}

impl Entry {
    /// The availability the index shows: the newest change in the history, else what `info.json` says.
    pub fn availability(&self) -> Availability {
        self.availability_change().map_or(self.info.availability, |(_, a)| a)
    }

    /// When availability last changed, and to what (`None`: never since the download).
    pub fn availability_change(&self) -> Option<(&str, Availability)> {
        self.history.iter().rev().find_map(|l| l.changes.availability.as_ref().map(|c| (l.at.as_str(), c.now)))
    }
}

impl Library {
    pub(crate) fn video_dir(&self, entry: &Entry) -> PathBuf {
        self.root.join(&entry.channel_dir)
    }

    /// The file stem of a video in `channel_dir`, found by the id in its name (the title may have changed since).
    pub fn stem_in(&self, channel_dir: &str, id: &tubekeep_core::VideoId) -> Option<String> {
        fs::read_dir(self.root.join(channel_dir)).ok()?.filter_map(Result::ok).find_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".info.json.zst")?;
            // A `.was-<stamp>` snapshot does not end in the bracketed id, so it never matches.
            (crate::names::video_id_of_stem(stem).as_ref() == Some(id)).then(|| stem.to_owned())
        })
    }

    /// Reads one video back from its files (what [`Library::scan`] does for all of them).
    pub fn read_one(&self, channel_dir: &str, stem: &str) -> Result<(Entry, Notes), FilesError> {
        let dir = self.root.join(channel_dir);
        let files: Vec<String> = fs::read_dir(&dir)
            .map_err(io_err(&dir))?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(stem))
            .collect();
        let mut notes = Notes::new();
        let entry = crate::read_entry(&dir, channel_dir, stem, &files, &mut notes)?;
        Ok((entry, notes))
    }

    /// Applies a refresh to the files: snapshots what is replaced, rewrites `info.json`, `.description`
    /// and `.nfo` as needed, swaps the thumbnail, and appends the history line. Returns the updated entry
    /// and the line (`None`: nothing changed, nothing written to the history).
    ///
    /// Order matters for crash safety: snapshots first, then the new files, the history line last, so a
    /// crash at any point leaves at worst an extra snapshot, never a lost old version.
    pub fn apply_refresh(&self, entry: &Entry, at: &str, fresh: Fresh<'_>) -> Result<(Entry, Option<HistoryLine>, Notes), FilesError> {
        let mut notes = Notes::new();
        let dir = self.video_dir(entry);
        let stem = &entry.stem;
        let path = |suffix: &str| dir.join(format!("{stem}{suffix}"));
        let was = format!(".was-{}", stamp(at));
        let mut next = entry.clone();
        let mut changes = Changes::default();
        let mut snapshot = None;

        match fresh {
            Fresh::Gone(now) => {
                changes.availability = Change::of(&entry.availability(), &now);
            }
            Fresh::Metadata { json, thumbnail } => {
                let mut json = json.clone();
                if let Some(o) = json.as_object_mut() {
                    o.remove("comments");
                }
                let new = VideoInfo::from_json(&json).map_err(|source| FilesError::Info { path: path(".info.json.zst"), source })?;
                let old = &entry.info;
                changes.title = Change::of(&old.title, &new.title);
                changes.description = Change::of(&old.description, &new.description);
                changes.tags = Change::of(&old.tags, &new.tags);
                changes.availability = Change::of(&entry.availability(), &new.availability);

                if let Some((bytes, ext)) = thumbnail {
                    changes.thumbnail = self.swap_thumbnail(entry, &was, &bytes, &ext, &mut notes)?;
                }

                // info.json: always the newest (view counts and the like move on every refresh); the old
                // one is snapshotted only when a watched field changed.
                let info_path = path(".info.json.zst");
                let old_json = read_zst_json(&info_path)?;
                if let (Some(n), Some(o)) = (json.as_object_mut(), old_json.as_object()) {
                    for k in DOWNLOAD_KEYS {
                        match o.get(*k) {
                            Some(v) => n.insert((*k).to_owned(), v.clone()),
                            None => n.remove(*k),
                        };
                    }
                }
                if changes.touches_metadata() || changes.availability.is_some() {
                    let name = format!("{stem}{was}.info.json.zst");
                    fs::copy(&info_path, dir.join(&name)).map_err(io_err(&info_path))?;
                    snapshot = Some(name);
                }
                write_zst(&info_path, &serde_json::to_vec(&json).unwrap_or_default())?;
                if changes.description.is_some() {
                    write_atomic(&path(".description"), new.description.as_bytes())?;
                }
                if changes.touches_metadata() {
                    write_atomic(&path(".nfo"), nfo::episode(&new).as_bytes())?;
                }
                next.info = new;
            }
        }

        if changes.is_empty() {
            return Ok((next, None, notes));
        }
        let line = HistoryLine { at: at.to_owned(), changes, snapshot };
        append_line(&path(".history.jsonl"), &line)?;
        next.history.push(line.clone());
        Ok((next, Some(line), notes))
    }

    /// Records new SponsorBlock segments in the history (the segments themselves are the index's and the
    /// community sidecar's). Returns the entry with the line added; nothing is written when nothing changed.
    pub fn record_sponsorblock(&self, entry: &Entry, at: &str, was: &[Span], now: &[Span]) -> Result<Option<Entry>, FilesError> {
        let Some(change) = SegmentsChange::of(was, now) else { return Ok(None) };
        let line = HistoryLine { at: at.to_owned(), changes: Changes { sponsorblock: Some(change), ..Changes::default() }, snapshot: None };
        append_line(&self.video_dir(entry).join(format!("{}.history.jsonl", entry.stem)), &line)?;
        let mut next = entry.clone();
        next.history.push(line);
        Ok(Some(next))
    }

    /// Replaces the thumbnail when `bytes` differ from the stored original; the old one is renamed to
    /// `<stem><was>.thumb.<ext>`. Returns that name when it swapped.
    pub(crate) fn swap_thumbnail(
        &self,
        entry: &Entry,
        was: &str,
        bytes: &[u8],
        ext: &str,
        notes: &mut Notes,
    ) -> Result<Option<String>, FilesError> {
        let dir = self.video_dir(entry);
        let stem = &entry.stem;
        let jpg = dir.join(format!("{stem}{}", crate::names::THUMB_SUFFIX));
        // The original as served: `.thumb.<ext>` for a non-JPEG, else the `-thumb.jpg` itself.
        let original = crate::THUMB_EXTS
            .iter()
            .map(|e| (dir.join(format!("{stem}.thumb.{e}")), *e))
            .find(|(p, _)| p.exists())
            .or_else(|| jpg.exists().then(|| (jpg.clone(), "jpg")));
        if let Some((p, _)) = &original
            && fs::read(p).map_err(io_err(p))? == bytes
        {
            return Ok(None);
        }
        let ext = if ext == "jpeg" { "jpg" } else { ext };
        let mut archived = None;
        if let Some((p, old_ext)) = original {
            let name = format!("{stem}{was}.thumb.{old_ext}");
            fs::rename(&p, dir.join(&name)).map_err(io_err(&p))?;
            archived = Some(name);
        }
        if ext == "jpg" {
            write_atomic(&jpg, bytes)?;
        } else {
            let new_original = dir.join(format!("{stem}.thumb.{ext}"));
            write_atomic(&new_original, bytes)?;
            if let Err(e) = crate::to_jpeg(&new_original, &jpg) {
                notes.push(format!("thumbnail: {e}; the .{ext} original is kept"));
            }
        }
        // A video downloaded without a thumbnail gets one now; that is no change worth a history line.
        Ok(archived)
    }
}

/// Reads `<stem>.history.jsonl`. A line that does not parse is reported and skipped, never fatal: the
/// file is append-only, so a torn last line after a crash must not hide the video.
pub(crate) fn read_history(path: &Path, notes: &mut Notes) -> Vec<HistoryLine> {
    let Ok(text) = fs::read_to_string(path) else { return Vec::new() };
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .filter_map(|(i, l)| match serde_json::from_str(l) {
            Ok(h) => Some(h),
            Err(e) => {
                notes.push(format!("{}: line {}: {e}; skipped", path.display(), i + 1));
                None
            }
        })
        .collect()
}

pub(crate) fn append_line(path: &Path, line: &HistoryLine) -> Result<(), FilesError> {
    use std::io::Write;
    let mut text = serde_json::to_string(line).unwrap_or_default();
    text.push('\n');
    let mut f = fs::OpenOptions::new().create(true).append(true).open(path).map_err(io_err(path))?;
    f.write_all(text.as_bytes()).map_err(io_err(path))?;
    f.sync_data().map_err(io_err(path))
}

pub(crate) fn read_zst_json(path: &Path) -> Result<Value, FilesError> {
    let bytes = zstd::decode_all(fs::File::open(path).map_err(io_err(path))?).map_err(io_err(path))?;
    serde_json::from_slice(&bytes).map_err(|source| FilesError::Json { path: path.to_owned(), source })
}

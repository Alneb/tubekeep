//! The library on disk (docs/LAYOUT.md).
//!
//! Two directions, one type:
//! - [`Library::finalize`]: a finished yt-dlp work directory → files in the library → an [`Entry`];
//! - [`Library::scan`]: the library → the same [`Entry`] values, read back from the files alone.
//!
//! The store indexes `Entry` values, so "delete the database and rebuild it" is `scan` + insert, and the
//! round-trip test proves the two directions agree.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use tubekeep_core::{ChannelId, Keep, VideoId};
use tubekeep_ytdlp::VideoInfo;

pub mod chapters;
pub mod comments;
pub mod history;
pub mod mediainfo;
pub mod names;
pub mod nfo;
mod own;
pub mod player;
mod replace;
pub mod subs;
pub use history::{Change, Changes, Fresh, HistoryLine, SegmentsChange, Span};
pub use own::Edit;

/// `<id>.probe.json` in a work directory: the metadata a download was started from (left out of the library).
pub const PROBE_JSON: &str = "probe.json";
/// What yt-dlp writes subtitles as (`--sub-format json3/srv3/vtt/best`).
const SUB_EXTS: &[&str] = &["json3", "srv1", "srv2", "srv3", "vtt", "ttml", "srt", "ass"];
/// Media containers: what yt-dlp may leave (merged or single-file formats), and what people add from elsewhere.
pub const MEDIA_EXTS: &[&str] = &[
    "mkv", "mp4", "webm", "m4a", "mka", "opus", "mov", "ogg", "mp3", "aac", "flac", "wav", "m4v", "avi", "wmv", "flv", "ts", "m2ts", "mpg",
    "mpeg", "3gp", "ogv",
];
/// Media files that are sound only (audio-only downloads).
pub const AUDIO_EXTS: &[&str] = &["m4a", "mka", "opus", "ogg", "mp3", "aac", "flac", "wav"];
/// The folder in the library where people put their own videos (docs/MANUAL.md).
pub const ADD_DIR: &str = "Add videos here";
/// `_tubekeep_source` of a video that did not come from YouTube.
pub const OWN_SOURCE: &str = "own";
pub const THUMB_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp"];

#[derive(Debug, thiserror::Error)]
pub enum FilesError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("yt-dlp left no media file for {0} in the work directory")]
    NoMedia(VideoId),
    #[error("{0} already exists in the library; refusing to overwrite it")]
    Exists(PathBuf),
    #[error("{path}: not valid JSON: {source}")]
    Json { path: PathBuf, source: serde_json::Error },
    #[error("{path}: {source}")]
    Info { path: PathBuf, source: tubekeep_ytdlp::YtError },
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> FilesError + '_ {
    move |source| FilesError::Io { path: path.to_owned(), source }
}

/// What the user decided about a video — the only state that is not YouTube's. Kept on disk as
/// `<stem>.tubekeep.json` so a rebuilt index loses nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserState {
    #[serde(flatten)]
    pub keep: Keep,
    /// RFC 3339, UTC.
    pub added_at: String,
    /// When the deeper comment pass was merged in (RFC 3339); `None` until it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments_deep_at: Option<String>,
}

/// A subtitle track as stored: the original (`<stem>.<label>.<ext>.zst`) and, when tubekeep could read
/// it, `<stem>.<label>.srt` + `.vtt`. `label` is the language, plus `.auto` for automatic captions.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SubtitleFile {
    pub lang: String,
    pub auto: bool,
    pub original_ext: String,
    pub converted: bool,
}

impl SubtitleFile {
    pub fn label(&self) -> String {
        if self.auto { format!("{}.auto", self.lang) } else { self.lang.clone() }
    }
}

/// One video in the library: what the files say.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub info: VideoInfo,
    /// Folder name under the library root (`<Channel> [UC…]`).
    pub channel_dir: String,
    /// File stem shared by the video and its sidecars.
    pub stem: String,
    /// Extension of the media file; `None` if it is missing (deleted watch-later video, or lost).
    pub media_ext: Option<String>,
    pub subtitles: Vec<SubtitleFile>,
    pub has_comments: bool,
    pub has_live_chat: bool,
    /// Where the video came from when tubekeep did not download it (`tubearchivist`): `info.json`'s
    /// `_tubekeep_source`, which a refresh carries over.
    pub imported_from: Option<String>,
    pub state: UserState,
    /// `<stem>.history.jsonl`, oldest first: every refresh that changed something.
    pub history: Vec<HistoryLine>,
}

impl Entry {
    pub fn media_rel_path(&self) -> Option<String> {
        self.media_ext.as_ref().map(|e| format!("{}/{}.{e}", self.channel_dir, self.stem))
    }
}

/// A non-fatal thing worth telling the user (a thumbnail that would not convert, an unreadable track,
/// a file the scan could not place). Every one is returned; none is swallowed.
pub type Notes = Vec<String>;

pub struct Library {
    pub root: PathBuf,
    /// Where the index and the caches live: `TUBEKEEP_STATE` (a fast disk), else `<root>/.tubekeep`.
    state: Option<PathBuf>,
}

/// The environment variable naming the state folder: the index database (and its daily copies) and every cache,
/// read on every page and every yt-dlp call, so it belongs on a fast disk. The library keeps the media, the
/// sidecars and its portable records (settings, cookies, playlists, the state export).
pub const STATE_ENV: &str = "TUBEKEEP_STATE";

impl Library {
    pub fn new(root: impl Into<PathBuf>) -> Library {
        let state = std::env::var_os(STATE_ENV).filter(|v| !v.is_empty()).map(PathBuf::from);
        Library { root: root.into(), state }
    }

    /// A library whose state folder is `state` (tests, and callers that do not read the environment).
    pub fn with_state(root: impl Into<PathBuf>, state: impl Into<PathBuf>) -> Library {
        Library { root: root.into(), state: Some(state.into()) }
    }

    /// The state folder: the index database, its daily copies and the caches.
    pub fn state_dir(&self) -> PathBuf {
        self.state.clone().unwrap_or_else(|| self.root.join(".tubekeep"))
    }

    /// Is the state folder somewhere else than the library's own `.tubekeep`?
    pub fn state_elsewhere(&self) -> bool {
        self.state.is_some()
    }

    /// tubekeep's own folder inside the library (`.tubekeep/`): the index, the run lock, scratch space.
    fn own(&self, rel: &str) -> PathBuf {
        self.root.join(".tubekeep").join(rel)
    }
    /// Small copies of the thumbnails for the grids (`<state>/cache/thumbs/`): made on first request, safe
    /// to delete, never backed up.
    pub fn thumb_cache(&self) -> PathBuf {
        self.state_dir().join("cache/thumbs")
    }
    /// The default index database (`<state>/index.db`; its daily copies go beside it, in `backups/`).
    pub fn index_db(&self) -> PathBuf {
        self.state_dir().join("index.db")
    }
    /// The index's place without a state folder (`<library>/.tubekeep/index.db`).
    pub fn library_index_db(&self) -> PathBuf {
        self.own("index.db")
    }
    /// The cookies file yt-dlp uses when it exists (uploaded in Settings → Cookies, or put there by hand).
    pub fn cookies_path(&self) -> PathBuf {
        self.own("cookies.txt")
    }
    /// yt-dlp's cache (player script, solved challenges): kept between calls, as a browser keeps it.
    pub fn ytdlp_cache_dir(&self) -> PathBuf {
        self.state_dir().join("yt-dlp-cache")
    }
    /// tubekeep's own short-lived cookie jar, used when there is no cookies file.
    pub fn session_cookies_path(&self) -> PathBuf {
        self.state_dir().join("session-cookies.txt")
    }
    /// One runner (download, refresh or scan) per library holds this lock.
    pub fn run_lock(&self) -> PathBuf {
        self.own("run.lock")
    }
    /// Per-video scratch directories for downloads in progress.
    pub fn work_dir(&self) -> PathBuf {
        self.own("work")
    }
    /// The library's settings file (`tubekeep config`, Settings in the UI).
    pub fn settings_path(&self) -> PathBuf {
        self.own("settings.json")
    }
    /// The settings; defaults when the file does not exist. A file that does not parse is an error, never
    /// silently replaced by defaults (that would quietly undo the owner's choices).
    pub fn load_settings(&self) -> Result<tubekeep_core::Settings, FilesError> {
        let path = self.settings_path();
        match fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|source| FilesError::Json { path, source }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(tubekeep_core::Settings::default()),
            Err(e) => Err(io_err(&path)(e)),
        }
    }
    pub fn save_settings(&self, s: &tubekeep_core::Settings) -> Result<(), FilesError> {
        let path = self.settings_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io_err(dir))?;
        }
        let bytes = serde_json::to_vec_pretty(s).map_err(|source| FilesError::Json { path: path.clone(), source })?;
        write_atomic(&path, &bytes)
    }
    /// YouTube playlists, one JSON file each (`tubekeep_core::Playlist`).
    pub fn playlists_dir(&self) -> PathBuf {
        self.own("playlists")
    }
    /// Writes (or replaces) a playlist's file. The id must look like a playlist id: it names the file.
    pub fn save_playlist(&self, p: &tubekeep_core::Playlist) -> Result<PathBuf, FilesError> {
        let dir = self.playlists_dir();
        let path = dir.join(format!("{}.json", p.id));
        if p.id.parse::<tubekeep_core::PlaylistId>().is_err() {
            return Err(FilesError::Io { path, source: io::Error::new(io::ErrorKind::InvalidInput, "not a playlist id") });
        }
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let bytes = serde_json::to_vec_pretty(p).map_err(|source| FilesError::Json { path: path.clone(), source })?;
        write_atomic(&path, &bytes)?;
        Ok(path)
    }
    /// Every playlist file; one that does not parse is reported in the second list, never guessed.
    pub fn load_playlists(&self) -> Result<(Vec<tubekeep_core::Playlist>, Vec<String>), FilesError> {
        let dir = self.playlists_dir();
        let mut ok = Vec::new();
        let mut bad = Vec::new();
        let rd = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((ok, bad)),
            Err(e) => return Err(io_err(&dir)(e)),
        };
        let mut paths: Vec<PathBuf> =
            rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
        paths.sort();
        for path in paths {
            match fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<tubekeep_core::Playlist>(&b).map_err(|e| e.to_string()))
            {
                Ok(p) => ok.push(p),
                Err(e) => bad.push(format!("{}: {e}", path.display())),
            }
        }
        Ok((ok, bad))
    }
    /// The state export: per-user watching + the queue, so losing the database loses nothing.
    pub fn state_file(&self) -> PathBuf {
        self.own("state/state.json")
    }

    /// The folder for a channel: an existing `… [UC…]` folder is reused even if the channel was renamed
    /// since (names are frozen); otherwise a new one is named from `name`.
    pub fn channel_dir_for(&self, id: &ChannelId, name: &str) -> Result<String, FilesError> {
        if self.root.is_dir() {
            for e in fs::read_dir(&self.root).map_err(io_err(&self.root))? {
                let e = e.map_err(io_err(&self.root))?;
                let n = e.file_name().to_string_lossy().into_owned();
                if e.path().is_dir() && names::channel_id_of_dir(&n).as_ref() == Some(id) {
                    return Ok(n);
                }
            }
        }
        Ok(names::channel_dir(name, id))
    }

    /// Moves everything yt-dlp left in `work` for `info.id` into the library, writes the sidecars, and
    /// returns the resulting [`Entry`]. `auto_langs` are the tracks that were requested as automatic
    /// captions (yt-dlp names manual and automatic tracks alike). `probe_json` is used only if yt-dlp
    /// did not write an info.json of its own.
    pub fn finalize(
        &self,
        work: &Path,
        info: &VideoInfo,
        probe_json: &Value,
        auto_langs: &[String],
        state: UserState,
    ) -> Result<(Entry, Notes), FilesError> {
        let mut notes = Notes::new();
        let id = info.id.as_str();
        let channel_dir = self.channel_dir_for(&info.channel_id, &info.channel_name)?;
        let dir = self.root.join(&channel_dir);
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let stem = names::video_stem(info.upload_date.as_deref(), &info.title, &info.id);
        let at = |suffix: &str| dir.join(format!("{stem}{suffix}"));

        // Sort out what yt-dlp left: `<id>.<rest>`; partial downloads are ignored.
        let mut media: Option<(PathBuf, String)> = None;
        let mut thumb: Option<(PathBuf, String)> = None;
        let mut tracks: Vec<(PathBuf, String, String)> = Vec::new(); // path, lang, ext
        let mut info_json_path = None;
        let mut description_path = None;
        for e in fs::read_dir(work).map_err(io_err(work))? {
            let p = e.map_err(io_err(work))?.path();
            let Some(name) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
            let Some(rest) = name.strip_prefix(&format!("{id}.")) else { continue };
            if rest.ends_with(".part") || rest.ends_with(".ytdl") || rest.contains(".temp") {
                continue;
            }
            match rest {
                "info.json" => info_json_path = Some(p),
                PROBE_JSON => {} // the probe the download ran from, not a sidecar
                "description" => description_path = Some(p),
                r if MEDIA_EXTS.contains(&r) => media = Some((p, r.to_owned())),
                r if THUMB_EXTS.contains(&r) => thumb = Some((p, r.to_owned())),
                r => match r.rsplit_once('.') {
                    Some((lang, ext)) if !lang.contains('.') => tracks.push((p.clone(), lang.to_owned(), ext.to_owned())),
                    _ => notes.push(format!("left in the work directory, not understood: {name}")),
                },
            }
        }
        let (media_path, media_ext) = media.ok_or_else(|| FilesError::NoMedia(info.id.clone()))?;
        let media_dest = at(&format!(".{media_ext}"));
        if media_dest.exists() {
            return Err(FilesError::Exists(media_dest));
        }

        // info.json: yt-dlp's own (it has the formats actually chosen), comments split off.
        let mut json = match &info_json_path {
            Some(p) => {
                let text = fs::read_to_string(p).map_err(io_err(p))?;
                serde_json::from_str::<Value>(&text).map_err(|source| FilesError::Json { path: p.clone(), source })?
            }
            None => {
                notes.push("yt-dlp wrote no info.json; the probe's JSON is kept instead".into());
                probe_json.clone()
            }
        };
        let comments = json.as_object_mut().and_then(|o| o.remove("comments"));
        let has_comments = matches!(&comments, Some(Value::Array(a)) if !a.is_empty());
        if let Some(c) = comments.filter(|_| has_comments) {
            write_zst(&at(".comments.json.zst"), &serde_json::to_vec(&c).unwrap_or_default())?;
        }
        write_zst(&at(".info.json.zst"), &serde_json::to_vec(&json).unwrap_or_default())?;
        if let Some(p) = description_path {
            move_file(&p, &at(".description"))?;
        }

        // Subtitles: originals compressed, SRT/VTT where readable; live chat on its own.
        let mut subtitles = Vec::new();
        let mut has_live_chat = false;
        for (path, lang, ext) in tracks {
            let bytes = fs::read(&path).map_err(io_err(&path))?;
            if lang == "live_chat" {
                write_zst(&at(".live_chat.json.zst"), &bytes)?;
                has_live_chat = true;
            } else {
                subtitles.push(store_track(&dir, &stem, &bytes, lang, &ext, auto_langs, &mut notes)?);
            }
            fs::remove_file(&path).map_err(io_err(&path))?;
        }
        subtitles.sort();

        // Thumbnail: `-thumb.jpg` for players; a non-JPEG original is kept beside it.
        if let Some((p, ext)) = thumb {
            let jpg = at(names::THUMB_SUFFIX);
            if ext == "jpg" || ext == "jpeg" {
                move_file(&p, &jpg)?;
            } else {
                let original = at(&format!(".thumb.{ext}"));
                move_file(&p, &original)?;
                if let Err(e) = to_jpeg(&original, &jpg) {
                    notes.push(format!("thumbnail: {e}; the .{ext} original is kept"));
                }
            }
        }

        write_atomic(&at(".nfo"), nfo::episode(info).as_bytes())?;
        let show = dir.join("tvshow.nfo");
        if !show.exists() {
            write_atomic(&show, nfo::show(&info.channel_name, &info.channel_id, "").as_bytes())?;
        }
        write_atomic(&at(".tubekeep.json"), &serde_json::to_vec_pretty(&state).unwrap_or_default())?;

        // The video last: once it is in place, everything about it already is.
        move_file(&media_path, &media_dest)?;

        let entry = Entry {
            info: VideoInfo::from_json(&json).unwrap_or_else(|_| info.clone()),
            channel_dir,
            stem,
            media_ext: Some(media_ext),
            subtitles,
            has_comments,
            has_live_chat,
            imported_from: source_of(&json),
            state,
            history: Vec::new(),
        };
        Ok((entry, notes))
    }

    /// Writes `<stem><suffix>` next to a video that is already in the library — data fetched after the
    /// download, such as `.community.json`. Atomic, like every other sidecar. `suffix` must start with `.`
    /// and must not be one of the names finalize owns (a programming error, so it is checked, not trusted).
    pub fn write_sidecar(&self, entry: &Entry, suffix: &str, bytes: &[u8]) -> Result<PathBuf, FilesError> {
        assert!(suffix.starts_with('.') && !suffix.contains('/'), "sidecar suffix {suffix:?}");
        let path = self.root.join(&entry.channel_dir).join(format!("{}{suffix}", entry.stem));
        write_atomic(&path, bytes)?;
        Ok(path)
    }

    /// The names of every file of one video in its channel folder: `<stem>.…` and `<stem>-…`.
    pub(crate) fn files_of(&self, channel_dir: &str, stem: &str) -> Result<Vec<String>, FilesError> {
        let dir = self.root.join(channel_dir);
        let mut mine = Vec::new();
        for e in fs::read_dir(&dir).map_err(io_err(&dir))? {
            let name = e.map_err(io_err(&dir))?.file_name().to_string_lossy().into_owned();
            // With a dot before it: a copy that chapters.rs was making when it was stopped.
            if name.strip_prefix('.').unwrap_or(&name).strip_prefix(stem).is_some_and(|rest| rest.starts_with('.') || rest.starts_with('-'))
            {
                mine.push(name);
            }
        }
        Ok(mine)
    }

    /// Removes every file of one video (media, sidecars, thumbnails, history, replaced versions): the files of
    /// `channel_dir` named `<stem>.…` or `<stem>-…`. The channel folder stays. Returns the removed names,
    /// sorted. Stops at the first file it cannot remove; the ones already gone are gone (deleting is what was
    /// asked, and a rescan indexes what is left).
    pub fn delete_video(&self, channel_dir: &str, stem: &str) -> Result<Vec<String>, FilesError> {
        assert!(names::video_id_of_stem(stem).is_some() && !stem.contains('/'), "not a video stem: {stem:?}");
        let dir = self.root.join(channel_dir);
        let mut mine = self.files_of(channel_dir, stem)?;
        // The state sidecar last: if something cannot be removed, the video is still described on disk.
        mine.sort_by_key(|n| (n.ends_with(".tubekeep.json"), n.clone()));
        for name in &mine {
            let path = dir.join(name);
            // Folders named after the video are other programs' (Jellyfin's `<stem>.trickplay`). A link is removed
            // as a link, never followed: what it points to is not this video's.
            let real_dir = fs::symlink_metadata(&path).map_err(io_err(&path))?.is_dir();
            if real_dir { fs::remove_dir_all(&path) } else { fs::remove_file(&path) }.map_err(io_err(&path))?;
        }
        Ok(mine)
    }

    /// Reads one video back from its files, given its channel folder's listing (as `fs::read_dir` names).
    pub fn entry(&self, channel_dir: &str, stem: &str, files: &[String]) -> Result<Entry, FilesError> {
        let mut notes = Vec::new();
        read_entry(&self.root.join(channel_dir), channel_dir, stem, files, &mut notes)
    }

    /// Reads the whole library back into entries, trusting only the bracketed ids (docs/LAYOUT.md).
    /// Entries come out sorted by channel folder, then stem.
    pub fn scan(&self) -> Result<(Vec<Entry>, Notes), FilesError> {
        let mut entries = Vec::new();
        let mut notes = Notes::new();
        let mut dirs: Vec<_> = fs::read_dir(&self.root)
            .map_err(io_err(&self.root))?
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        dirs.sort();
        for channel_dir in dirs {
            if names::channel_id_of_dir(&channel_dir).is_none() {
                if !channel_dir.starts_with('.') && channel_dir != ADD_DIR {
                    notes.push(format!("{channel_dir}/: not a channel folder (no [UC…] or [ownc-…] at the end); skipped"));
                }
                continue;
            }
            let dir = self.root.join(&channel_dir);
            let mut files: Vec<String> = fs::read_dir(&dir)
                .map_err(io_err(&dir))?
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            files.sort();
            for f in &files {
                let Some(stem) = f.strip_suffix(".info.json.zst") else { continue };
                // `<stem>.was-<stamp>`: a snapshot of a replaced info.json (history.rs), read with its video.
                if stem.rsplit_once(".was-").is_some_and(|(s, _)| names::video_id_of_stem(s).is_some()) {
                    continue;
                }
                if names::video_id_of_stem(stem).is_none() {
                    notes.push(format!("{channel_dir}/{f}: no [video id] in the name; skipped"));
                    continue;
                }
                entries.push(read_entry(&dir, &channel_dir, stem, &files, &mut notes)?);
            }
        }
        Ok((entries, notes))
    }
}

fn read_entry(dir: &Path, channel_dir: &str, stem: &str, files: &[String], notes: &mut Notes) -> Result<Entry, FilesError> {
    let info_path = dir.join(format!("{stem}.info.json.zst"));
    let bytes = zstd::decode_all(fs::File::open(&info_path).map_err(io_err(&info_path))?).map_err(io_err(&info_path))?;
    let json: Value = serde_json::from_slice(&bytes).map_err(|source| FilesError::Json { path: info_path.clone(), source })?;
    let info = VideoInfo::from_json(&json).map_err(|source| FilesError::Info { path: info_path.clone(), source })?;

    let with = |suffix: &str| files.iter().any(|f| f == &format!("{stem}{suffix}"));
    let media_ext = MEDIA_EXTS.iter().find(|e| with(&format!(".{e}"))).map(|e| (*e).to_owned());
    let prefix = format!("{stem}.");
    let mut subtitles: Vec<SubtitleFile> = files
        .iter()
        .filter_map(|f| f.strip_prefix(&prefix)?.strip_suffix(".zst"))
        .filter(|rest| !matches!(*rest, "info.json" | "comments.json" | "live_chat.json"))
        // Snapshots of replaced files (`.was-<stamp>.…`) belong to the history, not to the subtitles.
        .filter(|rest| !rest.starts_with("was-"))
        .filter_map(|rest| {
            let (label, ext) = rest.rsplit_once('.')?;
            let (lang, auto) = match label.strip_suffix(".auto") {
                Some(l) => (l, true),
                None => (label, false),
            };
            (!lang.contains('.')).then(|| SubtitleFile {
                lang: lang.to_owned(),
                auto,
                original_ext: ext.to_owned(),
                converted: with(&format!(".{label}.srt")),
            })
        })
        .collect();
    subtitles.sort();

    let state_path = dir.join(format!("{stem}.tubekeep.json"));
    let state = match fs::read(&state_path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|source| FilesError::Json { path: state_path.clone(), source })?,
        Err(_) => {
            notes.push(format!("{channel_dir}/{stem}: no .tubekeep.json; treated as archive"));
            UserState { keep: Keep::Archive, added_at: String::new(), comments_deep_at: None }
        }
    };
    Ok(Entry {
        info,
        channel_dir: channel_dir.to_owned(),
        stem: stem.to_owned(),
        media_ext,
        subtitles,
        has_comments: with(".comments.json.zst"),
        has_live_chat: with(".live_chat.json.zst"),
        imported_from: source_of(&json),
        state,
        history: history::read_history(&dir.join(format!("{stem}.history.jsonl")), notes),
    })
}

/// `_tubekeep_source` of an `info.json` (set by an import).
fn source_of(json: &Value) -> Option<String> {
    json.get("_tubekeep_source").and_then(Value::as_str).map(str::to_owned)
}

/// Write-then-rename, so a crash never leaves a half-written sidecar under its real name.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), FilesError> {
    let tmp = path.with_file_name(format!(".{}.tmp", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    fs::write(&tmp, bytes).map_err(io_err(&tmp))?;
    fs::rename(&tmp, path).map_err(io_err(path))
}

fn write_zst(path: &Path, bytes: &[u8]) -> Result<(), FilesError> {
    let packed = zstd::encode_all(bytes, 19).map_err(io_err(path))?;
    write_atomic(path, &packed)
}

/// rename(2), falling back to copy + delete across filesystems (the work directory may be a cache disk).
fn move_file(from: &Path, to: &Path) -> Result<(), FilesError> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let tmp = to.with_extension("partial-move");
    fs::copy(from, &tmp).map_err(io_err(from))?;
    fs::rename(&tmp, to).map_err(io_err(to))?;
    fs::remove_file(from).map_err(io_err(from))
}

/// Stores one subtitle track yt-dlp wrote: the original compressed, SRT and VTT beside it when it can be read.
/// `auto_langs` are the automatic-caption languages asked for (`fr-orig` is stored as `fr`, marked auto).
fn store_track(
    dir: &Path,
    stem: &str,
    bytes: &[u8],
    lang: String,
    ext: &str,
    auto_langs: &[String],
    notes: &mut Notes,
) -> Result<SubtitleFile, FilesError> {
    let at = |suffix: &str| dir.join(format!("{stem}{suffix}"));
    let auto = auto_langs.iter().any(|a| a == &lang);
    let lang = if auto { lang.trim_end_matches("-orig").to_owned() } else { lang };
    let mut sub = SubtitleFile { lang, auto, original_ext: ext.to_owned(), converted: false };
    let label = sub.label();
    write_zst(&at(&format!(".{label}.{ext}.zst")), bytes)?;
    match subs::SourceFormat::from_ext(ext).map(|f| subs::parse(f, &String::from_utf8_lossy(bytes))) {
        Some(Ok(cues)) if !cues.is_empty() => {
            write_atomic(&at(&format!(".{label}.srt")), subs::to_srt(&cues).as_bytes())?;
            write_atomic(&at(&format!(".{label}.vtt")), subs::to_vtt(&cues).as_bytes())?;
            sub.converted = true;
        }
        Some(Ok(_)) => notes.push(format!("subtitle {label}: no cues; original kept only")),
        Some(Err(e)) => notes.push(format!("subtitle {label}: {e}; original kept only")),
        None => notes.push(format!("subtitle {label}: .{ext} is kept as the original only")),
    }
    Ok(sub)
}

impl Library {
    /// Stores subtitle tracks fetched after the download (a refresh): every `<id>.<lang>.<ext>` yt-dlp left in
    /// `work`. A track the video lacked is added. A track it has is compared by its cues (or its bytes when they
    /// cannot be read): when YouTube now serves it differently, the old original is kept as
    /// `<stem>.was-<stamp>.<label>.<ext>.zst`, the new one takes its place and a history line at `at` names the
    /// kept files. Nothing is ever deleted. Files are removed from `work` as they are handled.
    pub fn update_subtitles(&self, entry: &Entry, work: &Path, auto_langs: &[String], at: &str) -> Result<SubtitlesUpdate, FilesError> {
        let dir = self.root.join(&entry.channel_dir);
        let id = entry.info.id.as_str();
        let stem = &entry.stem;
        let was = format!("was-{}", history::stamp(at));
        let mut up = SubtitlesUpdate::default();
        let mut names: Vec<String> = Vec::new();
        for e in fs::read_dir(work).map_err(io_err(work))? {
            let name = e.map_err(io_err(work))?.file_name().to_string_lossy().into_owned();
            names.push(name);
        }
        names.sort();
        for name in names {
            let p = work.join(&name);
            let Some(rest) = name.strip_prefix(&format!("{id}.")) else { continue };
            let Some((lang, ext)) = rest.rsplit_once('.') else { continue };
            if lang.contains('.') || lang == "live_chat" || rest == PROBE_JSON || !SUB_EXTS.contains(&ext) {
                continue;
            }
            let bytes = fs::read(&p).map_err(io_err(&p))?;
            let auto = auto_langs.iter().any(|a| a == lang);
            let label = if auto { format!("{}.auto", lang.trim_end_matches("-orig")) } else { lang.to_owned() };
            let old = entry.subtitles.iter().find(|t| t.label() == label);
            if let Some(old) = old {
                let old_path = dir.join(format!("{stem}.{label}.{}.zst", old.original_ext));
                let old_bytes = fs::File::open(&old_path).and_then(zstd::decode_all).map_err(io_err(&old_path))?;
                if same_track(&old_bytes, &old.original_ext, &bytes, ext) {
                    fs::remove_file(&p).map_err(io_err(&p))?;
                    continue;
                }
                let kept = format!("{stem}.{was}.{label}.{}.zst", old.original_ext);
                fs::rename(&old_path, dir.join(&kept)).map_err(io_err(&old_path))?;
                // The readable copies follow the new original (store_track rewrites them when it can read it).
                for derived in ["srt", "vtt"] {
                    let d = dir.join(format!("{stem}.{label}.{derived}"));
                    if d.exists() {
                        fs::remove_file(&d).map_err(io_err(&d))?;
                    }
                }
                up.replaced.push(label.clone());
                up.kept.push(kept);
            } else {
                up.added.push(label.clone());
            }
            store_track(&dir, stem, &bytes, lang.to_owned(), ext, auto_langs, &mut up.notes)?;
            fs::remove_file(&p).map_err(io_err(&p))?;
        }
        if !up.kept.is_empty() {
            let line = HistoryLine {
                at: at.to_owned(),
                changes: Changes { subtitles: Some(up.kept.clone()), ..Changes::default() },
                snapshot: None,
            };
            history::append_line(&dir.join(format!("{stem}.history.jsonl")), &line)?;
        }
        up.added.sort();
        up.replaced.sort();
        Ok(up)
    }
}

/// What [`Library::update_subtitles`] did.
#[derive(Debug, Default)]
pub struct SubtitlesUpdate {
    /// Labels of tracks the video did not have (`es`, `fr.auto`).
    pub added: Vec<String>,
    /// Labels of tracks YouTube now serves differently.
    pub replaced: Vec<String>,
    /// The files the replaced versions were kept as.
    pub kept: Vec<String>,
    pub notes: Notes,
}

/// Do two versions of a track say the same? Compared by their cues when both can be read (YouTube's files
/// differ in headers and formats from one fetch to the next), else by their bytes.
fn same_track(a: &[u8], a_ext: &str, b: &[u8], b_ext: &str) -> bool {
    let cues = |bytes: &[u8], ext: &str| {
        subs::SourceFormat::from_ext(ext).and_then(|f| subs::parse(f, &String::from_utf8_lossy(bytes)).ok()).map(|c| subs::to_vtt(&c))
    };
    match (cues(a, a_ext), cues(b, b_ext)) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

impl Library {
    /// Puts the video's subtitles inside its media file too (the sidecars stay: the player, the search and
    /// Jellyfin read those). Person-written tracks first, then automatic ones, each tagged with its language and
    /// titled `es` / `es (auto)`; the live chat is left out. Subtitles already inside are replaced, so running it
    /// again changes nothing. The file is rewritten beside itself and swapped in only when ffmpeg succeeded.
    /// Returns how many tracks went in (0: nothing to do, the file untouched).
    pub fn embed_subtitles(&self, entry: &Entry) -> Result<usize, String> {
        let Some(ext) = entry.media_ext.as_deref() else { return Ok(0) };
        let (codec, sidecar) = match ext {
            "mkv" => ("srt", "srt"),
            "mp4" | "m4v" | "mov" => ("mov_text", "srt"),
            "webm" => ("webvtt", "vtt"),
            _ => return Ok(0), // audio files and the rest: no subtitle streams there
        };
        let dir = self.root.join(&entry.channel_dir);
        let mut tracks: Vec<&SubtitleFile> = entry.subtitles.iter().filter(|t| t.converted && t.lang != "live_chat").collect();
        tracks.sort_by_key(|t| t.auto);
        let tracks: Vec<(&SubtitleFile, PathBuf)> = tracks
            .into_iter()
            .map(|t| (t, dir.join(format!("{}.{}.{sidecar}", entry.stem, t.label()))))
            .inspect(|(_, p)| repair_sidecar(p))
            .filter(|(_, p)| p.is_file() && embeddable(p))
            .collect();
        if tracks.is_empty() {
            return Ok(0);
        }
        let media = dir.join(format!("{}.{ext}", entry.stem));
        let tmp = dir.join(format!("{}.embedding.{ext}", entry.stem));
        // One ffmpeg run with these tracks; `Err` carries ffmpeg's own words.
        let run = |tracks: &[(&SubtitleFile, PathBuf)]| -> Result<(), String> {
            let mut c = std::process::Command::new("ffmpeg");
            c.args(["-nostdin", "-loglevel", "error", "-y", "-i"]).arg(&media);
            for (_, p) in tracks {
                sub_input(&mut c, p);
            }
            // Everything of the original but its old subtitles, then the new ones; streams copied, not re-encoded.
            c.args(["-map", "0", "-map", "-0:s"]);
            for i in 1..=tracks.len() {
                c.args(["-map", &i.to_string()]);
            }
            c.args(["-c", "copy", "-c:s", codec]);
            for (i, (t, _)) in tracks.iter().enumerate() {
                let lang = t.lang.split(['-', '_']).next().unwrap_or(&t.lang);
                let title = if t.auto { format!("{} (auto)", t.lang) } else { t.lang.clone() };
                c.args([format!("-metadata:s:s:{i}"), format!("language={lang}")]);
                c.args([format!("-metadata:s:s:{i}"), format!("title={title}")]);
            }
            c.arg(&tmp);
            let out = c.output().map_err(|e| format!("ffmpeg could not run: {e}"))?;
            if !out.status.success() {
                let _ = fs::remove_file(&tmp);
                return Err(format!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).trim()));
            }
            Ok(())
        };
        // A track ffmpeg cannot read stays a sidecar only; the others still go in.
        let mut tracks = tracks;
        if let Err(e) = run(&tracks) {
            let (readable, unreadable): (Vec<_>, Vec<_>) = tracks.into_iter().partition(|(_, p)| sub_converts(p, codec));
            if unreadable.is_empty() {
                return Err(e);
            }
            for (_, p) in &unreadable {
                eprintln!("[files] {}: {} stays beside the video only: ffmpeg cannot read it", entry.stem, p.display());
            }
            if readable.is_empty() {
                return Ok(0);
            }
            tracks = readable;
            run(&tracks)?;
        }
        fs::rename(&tmp, &media).map_err(|e| format!("{}: {e}", media.display()))?;
        Ok(tracks.len())
    }
}

/// Runs `c` like [`Command::output`], telling `progress(written, total)` about twice a second the size of `out`,
/// the file it writes. When `progress` answers false, the process is killed (its output then says it failed).
pub(crate) fn output_watched(
    c: &mut Command,
    out: &Path,
    total: u64,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    // Drained on their own threads, so a chatty ffmpeg never blocks on a full pipe.
    fn drain(r: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut v = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut v);
            }
            v
        })
    }
    let so = drain(child.stdout.take());
    let se = drain(child.stderr.take());
    let mut stopped = false;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        let written = fs::metadata(out).map(|m| m.len()).unwrap_or(0);
        if !stopped && !progress(written, total.max(written)) {
            stopped = true;
            let _ = child.kill();
        }
    };
    let mut stderr = se.join().unwrap_or_default();
    if stopped {
        stderr.extend_from_slice(b"\nstopped");
    }
    Ok(std::process::Output { status, stdout: so.join().unwrap_or_default(), stderr })
}

/// The longest cue text ffmpeg's subtitle decoders take whole: a longer one is cut off, often inside a character,
/// and the cut text is refused ("Invalid UTF-8 in decoded subtitles text"). Real cues are a few hundred bytes.
const MAX_CUE_BYTES: usize = 4096;

/// Whether a subtitle sidecar can go inside the media file: no cue over [`MAX_CUE_BYTES`]. A track that is one
/// cue holding a whole video's text (YouTube's machine translation does this now and then) stays a sidecar only.
pub(crate) fn embeddable(p: &std::path::Path) -> bool {
    let Ok(b) = fs::read(p) else { return false };
    let t = String::from_utf8_lossy(&b).replace("\r\n", "\n");
    t.split("\n\n").all(|cue| cue.len() <= MAX_CUE_BYTES)
}

/// Whether ffmpeg can turn this sidecar into a `codec` subtitle stream (tried alone, the output thrown away).
pub(crate) fn sub_converts(p: &std::path::Path, codec: &str) -> bool {
    let format = match codec {
        "mov_text" => "mp4",
        "webvtt" => "webvtt",
        _ => "srt",
    };
    let mut c = std::process::Command::new("ffmpeg");
    c.args(["-nostdin", "-loglevel", "error", "-y"]);
    sub_input(&mut c, p);
    c.args(["-map", "0:s", "-c:s", codec, "-f", format]).arg(if cfg!(windows) { "NUL" } else { "/dev/null" });
    c.output().is_ok_and(|o| o.status.success())
}

/// Repairs an SRT sidecar whose cues ran together (an import), before it goes into a media file: ffmpeg would read
/// it wrong ([`subs::repair_srt`]). Only where a file is actually rewritten: a check must not change files.
pub(crate) fn repair_sidecar(p: &std::path::Path) {
    if p.extension().is_some_and(|e| e == "srt")
        && let Ok(text) = fs::read_to_string(p)
        && let Some(fixed) = subs::repair_srt(&text)
        && write_atomic(p, fixed.as_bytes()).is_ok()
    {
        eprintln!("[files] {}: cues that ran together split again", p.display());
    }
}

/// `-i <subtitle file>` for ffmpeg, which refuses a text track that is not UTF-8 ("Invalid UTF-8 in decoded
/// subtitles text"): such a file (an old import, a hand-made one) is read as Windows-1252, which takes any byte.
pub(crate) fn sub_input(c: &mut std::process::Command, p: &std::path::Path) {
    if fs::read(p).is_ok_and(|b| std::str::from_utf8(&b).is_err()) {
        c.args(["-sub_charenc", "CP1252"]);
    }
    c.arg("-i").arg(p);
}

/// A channel's pictures under Jellyfin's names in its folder: the avatar is `poster.jpg`, the banner `banner.jpg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelArt {
    Poster,
    Banner,
}

impl ChannelArt {
    pub fn file(self) -> &'static str {
        match self {
            ChannelArt::Poster => "poster.jpg",
            ChannelArt::Banner => "banner.jpg",
        }
    }
}

impl Library {
    /// Whether the channel folder already has this picture.
    pub fn has_channel_art(&self, channel_dir: &str, art: ChannelArt) -> bool {
        self.root.join(channel_dir).join(art.file()).is_file()
    }

    /// A channel's picture as YouTube serves it now: written when it differs from the one kept (or none is).
    /// Returns whether the file changed.
    pub fn update_channel_art(&self, channel_dir: &str, art: ChannelArt, bytes: &[u8]) -> Result<bool, String> {
        let dir = self.root.join(channel_dir);
        let path = dir.join(art.file());
        let jpeg = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            bytes.to_vec()
        } else {
            let raw = dir.join(format!(".{}.download", art.file()));
            let out = dir.join(format!(".{}.new.jpg", art.file()));
            fs::write(&raw, bytes).map_err(|e| format!("{}: {e}", raw.display()))?;
            let done = to_jpeg(&raw, &out).and_then(|()| fs::read(&out).map_err(|e| e.to_string()));
            let _ = fs::remove_file(&raw);
            let _ = fs::remove_file(&out);
            done?
        };
        if fs::read(&path).is_ok_and(|old| old == jpeg) {
            return Ok(false);
        }
        write_atomic(&path, &jpeg).map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// The channel's `tvshow.nfo` (name and description, for Jellyfin), rewritten when they changed.
    pub fn update_channel_nfo(&self, channel_dir: &str, channel_id: &ChannelId, name: &str, description: &str) -> Result<bool, String> {
        let path = self.root.join(channel_dir).join("tvshow.nfo");
        let text = nfo::show(name, channel_id, description);
        if fs::read_to_string(&path).is_ok_and(|old| old == text) {
            return Ok(false);
        }
        write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// Writes a channel picture (JPEG kept as it is; PNG or WebP converted by ffmpeg). An existing one is never
    /// replaced: imported art stays.
    pub fn save_channel_art(&self, channel_dir: &str, art: ChannelArt, bytes: &[u8]) -> Result<(), String> {
        let dir = self.root.join(channel_dir);
        let path = dir.join(art.file());
        if path.is_file() {
            return Ok(());
        }
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return write_atomic(&path, bytes).map_err(|e| e.to_string());
        }
        let raw = dir.join(format!(".{}.download", art.file()));
        fs::write(&raw, bytes).map_err(|e| format!("{}: {e}", raw.display()))?;
        let done = to_jpeg(&raw, &path);
        let _ = fs::remove_file(&raw);
        done
    }
}

/// One frame through ffmpeg (on PATH in the image).
fn to_jpeg(src: &Path, dst: &Path) -> Result<(), String> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-i"])
        .arg(src)
        .args(["-frames:v", "1", "-q:v", "2"])
        .arg(dst)
        .output()
        .map_err(|e| format!("ffmpeg could not run: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}

/// The current time in RFC 3339 (UTC), for `UserState::added_at`.
pub fn now_rfc3339() -> String {
    jiff::Timestamp::now().to_string()
}

#[cfg(test)]
mod tests;

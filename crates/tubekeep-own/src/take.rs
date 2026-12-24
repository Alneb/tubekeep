//! One planned video into the library. The files are linked (same disk) or copied into a work folder, go through the
//! same [`Library::finalize`] as a download, and only when the video is in the library and in the index is the original
//! removed, if that was asked. A stop at any moment leaves the original where it was.

use crate::media::{self, Look};
use crate::plan::{Planned, ext};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use tubekeep_core::{Availability, ChannelId, Keep, VideoId, YtVideoId};
use tubekeep_files::{Fresh, Library, UserState, chapters, now_rfc3339};
use tubekeep_store::Store;
use tubekeep_ytdlp::VideoInfo;

/// What YouTube says about an id found in a file's name.
#[derive(Debug, Clone)]
pub enum Looked {
    Found(Box<Value>),
    /// It no longer serves the video.
    Gone(Availability),
    /// No answer to rely on (offline, a bot check): the file waits.
    NotNow(String),
}

/// Where videos are taken to, and who to ask about the YouTube ones.
pub struct Shelf<'a> {
    pub library: &'a Library,
    pub store: &'a Store,
    pub youtube: &'a dyn Fn(&YtVideoId) -> Looked,
}

/// What the user typed over the guesses; `None` keeps the guess.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wish {
    #[serde(default)]
    pub title: Option<String>,
    /// `YYYY-MM-DD`.
    #[serde(default)]
    pub date: Option<String>,
    /// The id in the name is not YouTube's, whatever it looks like.
    #[serde(default)]
    pub not_youtube: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// The originals stay.
    Keep,
    /// The originals go once the video is in the library.
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub id: ChannelId,
    pub name: String,
    /// Not in the library yet.
    pub new: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Taken {
    Added {
        id: VideoId,
        title: String,
    },
    /// The library has this very file (or this YouTube video): nothing was done, the original stays.
    Already {
        id: VideoId,
        title: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum TakeError {
    /// Trying again changes nothing until the file does.
    #[error("{0}")]
    Refused(String),
    /// May work later as it is: no room, YouTube not answering.
    #[error("{0}")]
    NotNow(String),
}

impl TakeError {
    fn io(path: &Path) -> impl FnOnce(io::Error) -> TakeError + '_ {
        move |e| {
            let what = path.file_name().unwrap_or_default().to_string_lossy();
            match e.kind() {
                io::ErrorKind::PermissionDenied => TakeError::Refused(format!("{what}: tubekeep may not read or move it (permissions)")),
                io::ErrorKind::StorageFull => TakeError::NotNow("the disk is full".into()),
                _ => TakeError::NotNow(format!("{what}: {e}")),
            }
        }
    }
}

const WORK: &str = "taking-";
const MAX_TEXT: u64 = 32 << 20;
const MAX_PICTURE: u64 = 32 << 20;

impl Shelf<'_> {
    /// The channel a name means: one the library has (by its name now, or the name its folder was given), an own one
    /// before one from YouTube; else a new own one.
    pub fn channel(&self, name: &str) -> Result<Channel, TakeError> {
        let name = tubekeep_files::names::sanitize(name);
        let name = if name.is_empty() { "My videos".to_owned() } else { name };
        let db = |e: tubekeep_store::StoreError| TakeError::NotNow(e.to_string());
        let same = |a: &str| tubekeep_files::names::sanitize(a).to_lowercase() == name.to_lowercase();
        let mut found: Option<Channel> = None;
        for c in self.store.find_channels(&[], 0, usize::MAX >> 1).map_err(db)?.items {
            let folder = self.store.channel_dir(&c.id).map_err(db)?;
            let folder_name = folder.as_deref().and_then(|d| d.rsplit_once(" [")).map_or("", |(n, _)| n);
            if (same(&c.name) || same(folder_name)) && (found.is_none() || c.id.is_own()) {
                found = Some(Channel { id: c.id, name: c.name, new: false });
            }
        }
        Ok(found.unwrap_or_else(|| Channel { id: ChannelId::own(crate::random()), name, new: true }))
    }

    /// Takes one video. `at` says where a file of the plan lies.
    pub fn take(
        &self,
        v: &Planned,
        wish: &Wish,
        modified: Option<i64>,
        channel: &Channel,
        at: &dyn Fn(&str) -> PathBuf,
        after: After,
    ) -> Result<Taken, TakeError> {
        let source = at(&v.file);
        let before = plain_file(&source)?;
        let look = media::look(&source, &v.file).map_err(TakeError::Refused)?;
        let youtube = v.youtube.clone().filter(|_| !wish.not_youtube).or_else(|| if wish.not_youtube { None } else { info_id(v, at) });
        let id = match &youtube {
            Some(y) => VideoId::from(y.clone()),
            None => media::own_id(&source).map_err(TakeError::io(&source))?,
        };
        if let Some(title) = self.title_of(&id)? {
            // Left by a stop between filing and removing: the very same file, so nothing is lost by finishing.
            if after == After::Remove && self.is_library_file(&id, &before)? {
                fs::remove_file(&source).map_err(TakeError::io(&source))?;
                return Ok(Taken::Added { id, title });
            }
            return Ok(Taken::Already { id, title });
        }

        let beside = Beside::read(v, at);
        let (json, gone) = match youtube.as_ref().filter(|_| !beside.is_complete(&id)).map(|y| (self.youtube)(y)) {
            Some(Looked::NotNow(why)) => return Err(TakeError::NotNow(format!("YouTube could not be asked about it: {why}"))),
            Some(Looked::Found(json)) => (from_youtube(*json, wish), None),
            Some(Looked::Gone(a)) => (own_json(&id, v, wish, modified, channel, &look, &beside), Some(a)),
            None if beside.is_complete(&id) => (from_youtube(beside.info.clone().unwrap_or_default(), wish), None),
            None => (own_json(&id, v, wish, modified, channel, &look, &beside), None),
        };
        let info = VideoInfo::from_json(&json).map_err(|e| TakeError::Refused(e.to_string()))?;

        let work = Work::new(self.library)?;
        let mut brought: Vec<&str> = Vec::new();
        // `m4v` is MP4 by another name, which browsers know only by the first.
        let kind = ext(&v.file);
        let kind = if kind == "m4v" { "mp4" } else { kind.as_str() };
        let put = work.0.join(format!("{id}.{kind}"));
        self.bring(&source, &put, before.size())?;
        plain_file(&put)?;
        brought.push(&v.file);
        let write = |rest: &str, bytes: &[u8]| {
            let p = work.0.join(format!("{id}.{rest}"));
            fs::write(&p, bytes).map_err(TakeError::io(&p))
        };
        for s in &v.subtitles {
            if let Some(bytes) = small(&at(&s.file), MAX_TEXT) {
                write(&format!("{}.{}", s.lang, ext(&s.file)), utf8(bytes).as_bytes())?;
                brought.push(&s.file);
            }
        }
        let given = v.picture.as_ref().and_then(|p| Some((p, small(&at(p), MAX_PICTURE)?)));
        match given.and_then(|(p, bytes)| Some((p, media::picture_ext(&bytes)?, bytes))) {
            Some((p, e, bytes)) => {
                write(e, &bytes)?;
                brought.push(p);
            }
            None => {
                if let Some(jpg) = media::picture(&source, &look) {
                    write("jpg", &jpg)?;
                }
            }
        }
        // Read for the metadata: what they said is in the library now.
        brought.extend(
            [(&v.info_json, beside.info.is_some()), (&v.nfo, beside.nfo.is_some()), (&v.description, beside.text.is_some())]
                .into_iter()
                .filter(|(_, read)| *read)
                .filter_map(|(f, _)| f.as_deref()),
        );
        write("info.json", &serde_json::to_vec(&json).unwrap_or_default())?;
        if !info.description.is_empty() {
            write("description", info.description.as_bytes())?;
        }

        let state = UserState { keep: Keep::Archive, added_at: now_rfc3339(), comments_deep_at: None };
        let (mut entry, notes) = self.library.finalize(&work.0, &info, &json, &[], state).map_err(|e| TakeError::NotNow(e.to_string()))?;
        for n in notes {
            eprintln!("[own] {}: {n}", entry.stem);
        }
        if let Some(a) = gone {
            entry = self.library.apply_refresh(&entry, &now_rfc3339(), Fresh::Gone(a)).map_err(|e| TakeError::NotNow(e.to_string()))?.0;
        }
        self.store.upsert(&entry).map_err(|e| TakeError::NotNow(e.to_string()))?;

        if after == After::Remove {
            remove_originals(&brought, &source, &before, at);
        }
        Ok(Taken::Added { id, title: info.title })
    }

    /// The channel's picture from a loose file, unless the channel has one. An original that is no JPEG is kept beside
    /// it. Returns whether it was used.
    pub fn channel_picture(&self, channel: &Channel, picture: &Path, after: After) -> Result<bool, TakeError> {
        use tubekeep_files::ChannelArt::Poster;
        let Some(dir) = self.store.channel_dir(&channel.id).map_err(|e| TakeError::NotNow(e.to_string()))? else { return Ok(false) };
        if !channel.id.is_own() || self.library.has_channel_art(&dir, Poster) {
            return Ok(false);
        }
        plain_file(picture)?;
        let Some(bytes) = small(picture, MAX_PICTURE) else { return Ok(false) };
        let Some(kind) = media::picture_ext(&bytes) else { return Ok(false) };
        self.library.save_channel_art(&dir, Poster, &bytes).map_err(TakeError::NotNow)?;
        if after == After::Remove {
            if kind != "jpg" {
                let kept = self.library.root.join(&dir).join(format!("poster-original.{kind}"));
                fs::write(&kept, &bytes).map_err(TakeError::io(&kept))?;
            }
            fs::remove_file(picture).map_err(TakeError::io(picture))?;
        }
        Ok(true)
    }

    fn title_of(&self, id: &VideoId) -> Result<Option<String>, TakeError> {
        Ok(self.store.video(id).map_err(|e| TakeError::NotNow(e.to_string()))?.map(|d| d.row.title))
    }

    /// Whether the library's file of `id` is this very file (another name of the same data).
    fn is_library_file(&self, id: &VideoId, this: &fs::Metadata) -> Result<bool, TakeError> {
        let row = self.store.video(id).map_err(|e| TakeError::NotNow(e.to_string()))?;
        let Some(rel) = row.and_then(|d| d.row.media) else { return Ok(false) };
        Ok(fs::metadata(self.library.root.join(rel)).is_ok_and(|m| (m.dev(), m.ino()) == (this.dev(), this.ino())))
    }

    /// A second name for the file on the same disk (instant, no space), else a copy, if there is room for one.
    fn bring(&self, from: &Path, to: &Path, size: u64) -> Result<(), TakeError> {
        if fs::hard_link(from, to).is_ok() {
            return Ok(());
        }
        room(self.library, size)?;
        let copied = fs::copy(from, to).map_err(TakeError::io(from))?;
        if copied == size { Ok(()) } else { Err(TakeError::NotNow("the file changed while it was copied".into())) }
    }
}

/// Refuses when `size` more bytes would leave less than the free space kept in the settings.
pub fn room(library: &Library, size: u64) -> Result<(), TakeError> {
    let reserve = library.load_settings().map(|s| s.files.reserve_gib).unwrap_or_default();
    let need = size.saturating_add(u64::from(reserve) << 30);
    match chapters::free_bytes(&library.root) {
        Some(free) if free < need => Err(TakeError::NotNow(format!(
            "not enough room: it needs {} GB, {} GB are free and Settings keeps {reserve} GiB free",
            tenths(size),
            tenths(free)
        ))),
        _ => Ok(()),
    }
}

fn tenths(bytes: u64) -> f64 {
    (bytes as f64 / 1e8).round() / 10.0
}

/// A work folder of its own, gone with the value.
struct Work(PathBuf);

impl Work {
    fn new(library: &Library) -> Result<Work, TakeError> {
        let dir = library.work_dir().join(format!("{WORK}{:016x}", crate::random()));
        fs::create_dir_all(&dir).map_err(TakeError::io(&dir))?;
        Ok(Work(dir))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Removes work folders a stop left behind (older than a day, so never one in use). They hold only links and copies.
pub fn clean_work(library: &Library) {
    let Ok(dir) = fs::read_dir(library.work_dir()) else { return };
    for e in dir.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(WORK)) {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 86_400);
        if old {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// The file's metadata, when it is a plain file: a link could point anywhere.
fn plain_file(path: &Path) -> Result<fs::Metadata, TakeError> {
    let m = fs::symlink_metadata(path).map_err(TakeError::io(path))?;
    if m.is_file() { Ok(m) } else { Err(TakeError::Refused("it is a link or something else than a file".into())) }
}

/// A companion file, when it is a plain file of a sensible size.
fn small(path: &Path, max: u64) -> Option<Vec<u8>> {
    let m = plain_file(path).ok()?;
    (m.len() > 0 && m.len() <= max).then(|| fs::read(path).ok()).flatten()
}

/// Old subtitle files are often Windows-1252: read as Latin letters instead of losing every accent.
fn utf8(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| {
        e.into_bytes()
            .iter()
            .map(|b| match b {
                0x80 => '€',
                0x85 => '…',
                0x91 => '‘',
                0x92 => '’',
                0x93 => '“',
                0x94 => '”',
                0x96 => '–',
                0x97 => '—',
                b => char::from(*b),
            })
            .collect()
    })
}

/// The originals of what was brought, the video only if it is still the file that was taken.
fn remove_originals(brought: &[&str], source: &Path, before: &fs::Metadata, at: &dyn Fn(&str) -> PathBuf) {
    let same = plain_file(source).is_ok_and(|now| (now.size(), now.mtime(), now.ino()) == (before.size(), before.mtime(), before.ino()));
    if !same {
        eprintln!("[own] {}: changed while it was taken in; the original stays", source.display());
        return;
    }
    for name in brought {
        let p = at(name);
        if let Err(e) = fs::remove_file(&p) {
            tubekeep_core::problems::report(
                "own videos",
                format!("{}: in the library, but the original could not be removed", p.display()),
                vec![e.to_string()],
            );
        }
    }
}

/// What lies beside the video, read.
struct Beside {
    info: Option<Value>,
    nfo: Option<String>,
    text: Option<String>,
}

impl Beside {
    fn read(v: &Planned, at: &dyn Fn(&str) -> PathBuf) -> Beside {
        let text = |f: &Option<String>| f.as_ref().and_then(|f| small(&at(f), MAX_TEXT)).map(utf8);
        Beside {
            info: text(&v.info_json).and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(Value::is_object),
            nfo: text(&v.nfo),
            text: text(&v.description),
        }
    }

    /// yt-dlp's own `info.json` of this YouTube video: nothing has to be asked.
    fn is_complete(&self, id: &VideoId) -> bool {
        id.youtube().is_some()
            && self.info.as_ref().is_some_and(|j| VideoInfo::from_json(j).is_ok_and(|i| &i.id == id && i.channel_id.youtube().is_some()))
    }

    fn info(&self, key: &str) -> Option<&str> {
        self.info.as_ref()?.get(key)?.as_str().map(str::trim).filter(|s| !s.is_empty())
    }

    /// The text of `<tag>` in the `.nfo`.
    fn nfo(&self, tag: &str) -> Option<String> {
        let x = self.nfo.as_deref()?;
        let from = x.find(&format!("<{tag}>"))? + tag.len() + 2;
        let inner = x[from..].split(&format!("</{tag}>")).next()?;
        let inner = inner.trim().strip_prefix("<![CDATA[").and_then(|s| s.strip_suffix("]]>")).unwrap_or(inner);
        let plain = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")]
            .iter()
            .fold(inner.trim().to_owned(), |s, (a, b)| s.replace(a, b));
        (!plain.is_empty()).then_some(plain)
    }
}

/// The YouTube id an `info.json` from yt-dlp gives, for a file whose name lacks it.
fn info_id(v: &Planned, at: &dyn Fn(&str) -> PathBuf) -> Option<YtVideoId> {
    let j = Beside::read(&Planned { nfo: None, description: None, ..v.clone() }, at).info?;
    let from = |k: &str| j.get(k).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    (from("extractor_key") == "youtube" || from("extractor") == "youtube").then(|| j.get("id")?.as_str()?.parse().ok()).flatten()
}

/// YouTube's own metadata, marked as belonging to a file that was added.
fn from_youtube(mut json: Value, wish: &Wish) -> Value {
    tubekeep_files::history::forget_download(&mut json);
    if let Some(o) = json.as_object_mut() {
        o.insert("_tubekeep_source".into(), json!("file"));
        if let Some(t) = wish.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            o.insert("title".into(), json!(t));
        }
        if let Some(d) = compact_date(wish.date.as_deref()) {
            o.insert("upload_date".into(), json!(d));
        }
    }
    json
}

/// `2024-05-03` → `20240503`, when it is a date.
pub(crate) fn compact_date(d: Option<&str>) -> Option<String> {
    let d: jiff::civil::Date = d?.trim().parse().ok()?;
    (1..=9999).contains(&d.year()).then(|| d.strftime("%Y%m%d").to_string())
}

/// The `info.json` of a video nobody else describes, in yt-dlp's words so that everything that reads one can.
fn own_json(id: &VideoId, v: &Planned, wish: &Wish, modified: Option<i64>, channel: &Channel, look: &Look, beside: &Beside) -> Value {
    let filled = |s: Option<String>| s.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let title = filled(wish.title.clone())
        .or_else(|| beside.info("title").map(str::to_owned))
        .or_else(|| beside.nfo("title"))
        .unwrap_or_else(|| v.title.clone());
    let changed = modified.and_then(|t| jiff::Timestamp::from_second(t).ok()).map(|t| t.strftime("%Y%m%d").to_string());
    let date = compact_date(wish.date.as_deref())
        .or_else(|| beside.info("upload_date").filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit())).map(str::to_owned))
        .or_else(|| ["aired", "premiered"].iter().find_map(|t| compact_date(beside.nfo(t).as_deref())))
        .or_else(|| compact_date(v.date.as_deref()))
        .or_else(|| compact_date(look.date().as_deref()))
        .or(changed);
    let description = beside
        .info("description")
        .map(str::to_owned)
        .or_else(|| beside.text.clone())
        .or_else(|| beside.nfo("plot"))
        .or_else(|| look.description().map(str::to_owned))
        .unwrap_or_default();
    let mut o = Map::new();
    let mut set = |k: &str, v: Value| {
        if !v.is_null() {
            o.insert(k.to_owned(), v);
        }
    };
    set("_tubekeep_source", json!(tubekeep_files::OWN_SOURCE));
    // What the file was called, for whoever looks for it later.
    set("_original_name", json!(crate::plan::base(&v.file)));
    set("id", json!(id));
    set("title", json!(title));
    set("description", json!(description.trim()));
    set("channel", json!(channel.name));
    set("channel_id", json!(channel.id));
    set("uploader", json!(channel.name));
    set("upload_date", json!(date));
    set("duration", json!(look.info.duration_s.round() as u64));
    if let Some(s) = look.info.video.first() {
        set("width", json!(s.width));
        set("height", json!(s.height));
        set("fps", json!(s.fps));
    }
    // From another site's `info.json`: where it came from, and what it is about.
    for k in ["webpage_url", "extractor_key", "language", "tags", "categories", "chapters"] {
        if let Some(x) = beside.info.as_ref().and_then(|j| j.get(k)) {
            set(k, x.clone());
        }
    }
    Value::Object(o)
}
